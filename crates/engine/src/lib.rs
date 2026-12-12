//! engine — パイプライン統合。二段 API: load（URL+Hal→Document）と
//! render（Document+幅→Frame）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md §engine API。
//! 実装 Plan は docs/implement/07_stage7_engine_shell.md。
//!
//! - セッションコンテキスト（FontCtx＝Font＋グリフキャッシュ）を
//!   ナビゲーションを跨いで保持する（契約）
//! - ナビ状態（履歴・ブックマーク）は持たない（shell 層の責務）

#![cfg_attr(not(test), no_std)]
// `as_chunks` は Rust 1.88 で入った API。言語機能・新しい std API への依存を増やさない方針
// （移植性最上位・hal-android の trait upcasting 回避と同じ判断）で `chunks_exact` を保つ（T-07）。
#![allow(clippy::chunks_exact_to_as_chunks)]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::sync::Arc;

use dom::{Dom, NodeKind};
use hal::{FontProvider, Net, NetError};
use layout::Rect;
use urlmin::Url;

mod forms;
mod refresh;
pub use refresh::{MAX_FOLLOW_DELAY_SECS, MAX_REFRESH_HOPS};
pub use forms::{form_urlencode, ControlAction, FORM_URLENCODED};
pub use layout::ControlKind;

/// 1 ページの画像取得試行の上限（**ユニーク URL 数**。architecture/01 §9 で遅延読込へ
/// 移行後も URL 単位で会計＝同一 URL 複数ノードは 1 試行に dedup。失敗 URL も
/// 計上する＝大量の失敗 URL による帯域濫用を抑える。architecture/01 §取得とガード）
pub const MAX_IMAGE_FETCHES: usize = 32;
/// 1 ページのデコード済み RGBA 総量上限（バイト。超過画像は破棄・その試行は
/// Failed 記録）。クリック取得の累積に対して有界性を保つ（architecture/01 §9）。
pub const MAX_DECODED_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// 画像ノードの取得試行結果（architecture/01 §9）。map に無い＝未試行プレースホルダ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImgLoadState {
    /// 取得・デコード成功（image_refs に ref あり）
    Loaded,
    /// 取得/デコード失敗 or 予算超過（再試行しない）
    Failed,
}

/// build_document の charset 扱い（architecture/01 charset-decode）。
/// `Detect` はネットワーク文書＝charset 検出（ヒント=HTTP Content-Type・None 可）、
/// `Utf8` は内部/デコード済み文書＝UTF-8 として扱い検出しない。
enum Charset<'a> {
    Detect(Option<&'a str>),
    Utf8,
}

/// load の出力（GLOSSARY: Document）
pub struct Document {
    /// リダイレクト後の最終 URL（相対解決の基底）
    pub final_url: String,
    /// `<title>`・無ければ URL
    pub title: String,
    pub dom: Dom,
    /// 文書順（link/style の出現順）の author シート
    pub sheets: Vec<css::Stylesheet>,
    /// 画像ストア本体（rasterize が借りる）。**遅延読込**（architecture/01 §9）: load
    /// 時は空。load_image/load_all_images でクリック取得のたびに push で伸びる
    /// 1 枚ずつ `Arc` に入れる（[`Page`] が画素を複写せずに写しを持てるように・architecture/01 §8）。
    pub images: Vec<Arc<imagedec::RgbaImage>>,
    /// dom arena index → 画像参照（layout への受け渡し表）。取得済みノードのみ
    pub image_refs: layout::ImageMap,
    /// 画像ノード（arena index）→ 取得試行の結果（architecture/01 §9）。無い＝未試行
    /// （プレースホルダ）。render の alt フォールバック判定（Failed→alt）に使う
    pub img_load: alloc::collections::BTreeMap<usize, ImgLoadState>,
    /// 絶対 URL → ストア index（`None`＝取得/デコード失敗を記録し再試行を抑止）。
    /// URL 単位 dedup（同一 URL 複数ノードで再 fetch しない・§1.2① 帯域最小）と
    /// ユニーク URL 試行上限（len() ≦ MAX_IMAGE_FETCHES）の会計（architecture/01 §9 M2）
    pub loaded_by_url: alloc::collections::BTreeMap<String, Option<usize>>,
    /// デコード済み RGBA の累積バイト（MAX_DECODED_IMAGE_BYTES の会計・dedup 後）
    pub decoded_bytes: usize,
    /// 文書ごとの通し番号（作るたびに変わる）。フォーム部品の node（arena index）は文書を
    /// 跨ぐと別の要素を指すので、[`ControlRef`] がこの番号と組になり、違う文書では効かない
    pub serial: u32,
    /// フォームの送信（POST）の結果の文書か（[`hal::Response::post_result`]）。shell は戻る・
    /// 再読み込みでこの文書を取り直さない（POST を再送しない・architecture/02 §6.6）
    pub post_result: bool,
    /// 文書の文字コード（検出した結果。内部ページ・プレーンテキストは UTF-8）。フォームはこれで
    /// 送る（HTML §4.10.21.6・architecture/01 §10）
    pub encoding: charsetmin::Encoding,
    /// 最初の有効な `<meta http-equiv=refresh>`（待ち秒・解決前の URL。ネットワークの HTML だけ）。
    /// 辿るかは [`Engine::load_request`] が決める（refresh.rs）
    pub refresh: Option<(u64, Option<String>)>,
}

/// 文書の通し番号の元（プロセスで 1 つ。Engine が複数あっても重ならない）
static DOC_SERIAL: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);

/// フォーム部品の指し先: 文書の通し番号と部品の node の組（architecture/01 §4 forms-get）。
/// shell はクリック時に [`ControlArea::target`] で受け取り、そのまま engine へ返す。
/// 読込中や戻った後など、その間に文書が替わっていれば engine は何もしない
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlRef {
    pub doc: u32,
    pub node: usize,
}

/// render の出力（GLOSSARY: Frame）
pub struct Frame {
    /// RGBA ピクセル（幅×高さ×4）
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// リンク領域（ページ座標——shell がスクロールを加味してヒットテスト）
    pub links: Vec<LinkArea>,
    /// 動画のプラットフォームオーバーレイ矩形（ページ座標）。shell が
    /// この矩形にネイティブ動画サーフェスを重ねる（エンジンは復号しない
    /// ——roadmap/03）。本 closure では paint がプレースホルダを RGBA に焼く。
    pub videos: Vec<VideoArea>,
    /// 未取得画像プレースホルダの hit 領域（ページ座標・物理 px）。shell が
    /// スクロールを加味してヒットテストし、クリックで load_image を呼ぶ
    /// （遅延リソース読込——architecture/01 §9）。
    pub image_areas: Vec<ImageArea>,
    /// 高さ上限で切り詰めたか
    pub truncated: bool,
}

impl Frame {
    /// ページ座標 `(x, y)` にある未取得画像プレースホルダの dom index（無ければ `None`）。
    /// 定義は [`image_area_at`]（`Page` と共有）。
    pub fn image_at(&self, x: f32, y: f32) -> Option<usize> {
        image_area_at(&self.image_areas, x, y)
    }
}

/// 未取得画像プレースホルダの当たり判定。両 shell のクリック／タップの当たり判定の唯一の定義
/// （座標はスクロールを加味したページ座標・物理 px——T-05）。
fn image_area_at(areas: &[ImageArea], x: f32, y: f32) -> Option<usize> {
    areas.iter().find(|a| a.rect.contains(x, y)).map(|a| a.node)
}

/// レイアウトの高さの上限（物理 px）。帯の描画（[`Engine::paint_band`]）には画素の上限を
/// 掛けない代わりに、ページの高さをここで切る（architecture/01 §6）。f32 の座標の精度
/// （1,000,000 で 0.0625px）と、Android の `int` の scrollY に収まる大きさ。
pub const MAX_LAYOUT_HEIGHT_PX: u32 = 1_000_000;

/// [`Engine::layout_page`] の出力。レイアウトとディスプレイリストまでを全ページで持ち、
/// 画素は持たない（帯は [`Engine::paint_band`] で描く——architecture/01 §8）。座標はすべて
/// 物理 px のページ座標。shell は描画を別スレッドで行うとき、帯を描く側に原本を残して
/// 当たり判定の側へ複製を渡してよい。
#[derive(Clone)]
pub struct Page {
    /// 倍率を掛けた後のディスプレイリスト
    list: paint::DisplayList,
    /// 物理 px の幅
    pub width: u32,
    /// 物理 px のページの高さ（1 以上・[`MAX_LAYOUT_HEIGHT_PX`] で切る）
    pub height: u32,
    pub links: Vec<LinkArea>,
    pub videos: Vec<VideoArea>,
    pub image_areas: Vec<ImageArea>,
    /// フォーム部品の当たり判定（ページ座標・物理 px・architecture/01 §4 forms-get）。
    /// shell はクリック／タップで [`Engine::activate_control`] を呼ぶ
    pub controls: Vec<ControlArea>,
    /// レイアウトの高さの上限で切ったか
    pub truncated: bool,
    /// 元の文書の通し番号（[`Document::serial`]）。shell が「クリックしたときの文書」を
    /// worker へ伝えるのに使う（その間に文書が替わったかを確かめる）
    pub doc: u32,
    /// 作ったときの画像ストアの写し（`Arc` の複製だけで画素は複写しない）。帯の描画は
    /// これを読むので、`Page` だけで描ける（Document を持たないスレッドでも描ける）
    images: Vec<Arc<imagedec::RgbaImage>>,
}

impl Page {
    /// ページ座標 `(x, y)` にある未取得画像プレースホルダの dom index（無ければ `None`）。
    pub fn image_at(&self, x: f32, y: f32) -> Option<usize> {
        image_area_at(&self.image_areas, x, y)
    }

    /// ページ座標 `(x, y)` にあるフォーム部品（無ければ `None`）。両 shell の当たり判定の
    /// 唯一の定義
    pub fn control_at(&self, x: f32, y: f32) -> Option<&ControlArea> {
        self.controls.iter().find(|c| c.rect.contains(x, y))
    }
}

/// フォーム部品の当たり判定（architecture/01 §4 forms-get）。
#[derive(Debug, Clone)]
pub struct ControlArea {
    pub rect: Rect,
    /// 部品の dom arena index
    pub node: usize,
    /// 部品の文書の通し番号（[`Document::serial`]）
    pub doc: u32,
    pub kind: layout::ControlKind,
}

impl ControlArea {
    /// [`Engine::activate_control`] などに渡す指し先
    pub fn target(&self) -> ControlRef {
        ControlRef { doc: self.doc, node: self.node }
    }
}

/// 未取得画像プレースホルダの hit 領域（architecture/01 §9）。
#[derive(Debug, Clone)]
pub struct ImageArea {
    pub rect: Rect,
    /// 対象 `<img>` の dom arena index（load_image に渡す）
    pub node: usize,
}

/// リソース・フィルタの manifest 種別（roadmap/22 §3）。今は Image のみ。
/// CSS/iframe/JS は forward（列挙対象を広げる際に variant 追加・additive）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Image,
}

/// フェッチ候補（manifest の 1 要素・roadmap/22 §3）。engine は fetch せず列挙する。
/// shell が per-site ポリシー（種別既定＋blacklist）で候補を絞り、許可分だけ
/// 既存の `load_image` で取得する（取得実行 = engine・ポリシー = shell の分界）。
#[derive(Debug, Clone)]
pub struct ResourceCandidate {
    pub kind: ResourceKind,
    /// 対象ノードの dom arena index（`load_image` に渡す）
    pub node: usize,
    /// `doc.final_url` を基底に解決済みの絶対 URL（blacklist 判定・表示用）
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct LinkArea {
    pub rect: Rect,
    /// 絶対 URL 解決済み
    pub href: String,
    /// 同一ページ内アンカー（`#foo`）のとき、目標スクロール Y（ページ座標・物理 px）。
    /// `Some(y)`＝shell はその Y へ絶対スクロール（navigate しない）。`None`＝従来の
    /// navigate リンク。architecture/01。
    pub anchor_y: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct VideoArea {
    pub rect: Rect,
    /// 再生元（絶対 URL 解決済み。`<video src>`・無ければ最初の `<source src>`）
    pub src: String,
    /// 静止画 poster（絶対 URL・無ければ None）
    pub poster: Option<String>,
}

#[derive(Debug)]
pub enum LoadError {
    Net(NetError),
    /// HTML でも text 系でもない Content-Type
    UnsupportedContent(Option<String>),
    InvalidUrl,
}

/// セッションコンテキスト。FontCtx をナビゲーションを跨いで保持。
pub struct Engine {
    font: Option<paint::FontCtx>,
}

impl Engine {
    pub fn new() -> Self {
        Engine { font: None }
    }

    /// FontProvider からフォントを（初回のみ）構築する。
    /// CJK グリフを含むことは供給側の契約（architecture/02）。
    pub fn ensure_font(
        &mut self,
        provider: &dyn FontProvider,
    ) -> Result<(), &'static str> {
        if self.font.is_none() {
            self.font = Some(paint::FontCtx::new(provider.sans_font())?);
        }
        Ok(())
    }

    /// フェッチ（外部 CSS 含む）＋パース。
    pub fn load(&mut self, url: &str, net: &dyn Net) -> Result<Document, LoadError> {
        self.load_from(url, None, net)
    }

    /// [`Engine::load`] に参照元を添える（リンク・フォームで移動したときの元の文書の最終 URL。
    /// Referer・architecture/02 §6.6）。入力した URL・ブックマーク・戻るは参照元なし（`load`）
    pub fn load_from(
        &mut self,
        url: &str,
        referrer: Option<&str>,
        net: &dyn Net,
    ) -> Result<Document, LoadError> {
        let req = hal::Request { url, initiator: referrer, top_level: true, post: None, redirected_from: None };
        self.load_request(&req, net)
    }

    /// 要求を送って文書にする（フォームの POST を含む・architecture/02 §6.6）。`req.top_level` は
    /// true であること（文書の取得）
    pub fn load_request(
        &mut self,
        req: &hal::Request<'_>,
        net: &dyn Net,
    ) -> Result<Document, LoadError> {
        let res = net.fetch_request(req).map_err(LoadError::Net)?;
        let post_result = res.post_result;
        let mut doc = self.document_from(res, net)?;
        doc.post_result = post_result;
        // `<meta http-equiv=refresh>` を同じ移動の中で辿る（redirect の 1 hop と同じ扱い＝履歴は
        // 置き換え。条件と標準との差は refresh.rs）
        for _ in 0..MAX_REFRESH_HOPS {
            let Some(to) = refresh::target(&doc.refresh, &doc.final_url, doc.encoding) else {
                return Ok(doc);
            };
            // 要求を起こしたのは refresh の文書（Referer・SameSite の規則は Net）。Net には refresh の
            // 文書からの redirect の hop として渡し、egress の分類（tracking param の除去）に掛ける
            // （architecture/02 §6.3。Cookie は中継の文書のリンクを押したのと同じ＝pending-decision/T-37-1）
            let from = doc.final_url.clone();
            let hop = hal::Request {
                url: &to,
                initiator: Some(&from),
                top_level: true,
                post: None,
                redirected_from: Some(&from),
            };
            match net.fetch_request(&hop).map_err(LoadError::Net).and_then(|res| self.document_from(res, net)) {
                Ok(next) => doc = next,
                // 辿れなかったことを見せる（中継の文書は白紙のことが多い＝直す前と区別が付かない）
                Err(_) => return Ok(self.refresh_notice("このページは次のページへ移動しようとしましたが、読み込めませんでした。", &to, &from)),
            }
        }
        // 上限で打ち切った文書がまだ辿る先を持つ（中継の文書は CSS も取っていない）→ 案内にする
        match refresh::target(&doc.refresh, &doc.final_url, doc.encoding) {
            Some(to) => {
                let from = doc.final_url.clone();
                Ok(self.refresh_notice("自動の移動が続きすぎるので止めました。", &to, &from))
            }
            None => Ok(doc),
        }
    }

    /// 自動の移動を辿れなかったときの案内の文書（行き先へのリンクを置く。基底は中継の文書の URL）
    fn refresh_notice(&mut self, why: &str, to: &str, base: &str) -> Document {
        let html = format!(
            "<title>自動の移動ができませんでした</title><h1>自動の移動ができませんでした</h1>\
             <p>{why}</p><p><a href=\"{0}\">{0}</a></p>",
            escape_html(to)
        );
        self.parse_html(html.as_bytes(), base)
    }

    fn document_from(&mut self, res: hal::Response, net: &dyn Net) -> Result<Document, LoadError> {
        let ct = res.content_type.as_deref().unwrap_or("");
        let is_html = ct.contains("html") || ct.is_empty();
        let is_text = ct.starts_with("text/");
        if !is_html && !is_text {
            return Err(LoadError::UnsupportedContent(res.content_type));
        }
        if is_html {
            // ネットワーク HTML: charset 検出（ヒント=Content-Type）——architecture/01
            Ok(self.build_document(
                &res.body,
                &res.final_url,
                Some(net),
                Charset::Detect(res.content_type.as_deref()),
            ))
        } else {
            // text 系の非 HTML はプレーンテキストとして包んで描画（契約）。
            // charset は本文で検出して UTF-8 化する（Shift_JIS のプレーンテキスト
            // 対応）。包装後は UTF-8 既知なので再検出させない（二重デコード回避
            // ——architecture/01 §4）。
            let text =
                charsetmin::decode_document(&res.body, res.content_type.as_deref());
            let escaped = escape_html(&text);
            let html_src =
                format!("<html><body><pre>{escaped}</pre></body></html>");
            Ok(self.build_document(
                html_src.as_bytes(),
                &res.final_url,
                None,
                Charset::Utf8,
            ))
        }
    }

    /// エラーページ・内部ページ（about:）用のパース入口（契約で公開）。
    /// 外部 CSS の取得は行わない。入力は自前生成の UTF-8（検出しない）。
    pub fn parse_html(&mut self, bytes: &[u8], base_url: &str) -> Document {
        self.build_document(bytes, base_url, None, Charset::Utf8)
    }

    fn build_document(
        &mut self,
        bytes: &[u8],
        final_url: &str,
        net: Option<&dyn Net>,
        charset: Charset,
    ) -> Document {
        let network_html = matches!(charset, Charset::Detect(_));
        let (dom, encoding) = match charset {
            // ネットワーク文書は charset 検出→UTF-8 正規化（ヒント任意）。検出した文字コードは
            // フォームの送信に使う（architecture/01 §10）
            // 検出は 1 回だけ（表示と送信の文字コードがずれないように）
            Charset::Detect(ct) => {
                let enc = charsetmin::detect(bytes, ct);
                (html::parse_str(&charsetmin::decode(bytes, enc)), enc)
            }
            // 内部/デコード済みは UTF-8 として扱う
            Charset::Utf8 => (html::parse(bytes), charsetmin::Encoding::Utf8),
        };
        let title = extract_title(&dom, final_url);
        let refresh = if network_html { refresh::find(&dom) } else { None };
        // 辿る refresh を持つ中継の文書は描かないので CSS を取りに行かない（通信と時間を省く。
        // 辿れなかったときは案内の文書に替わる＝load_request）
        let net = if refresh::target(&refresh, final_url, encoding).is_some() { None } else { net };
        let sheets = collect_sheets(&dom, final_url, net, encoding);
        // 画像は **load 時に取得しない**（遅延読込——architecture/01 §9）。render が
        // 未取得ノードを placeholder 化し、ユーザークリックで load_image が
        // 個別取得する。net は CSS 取得にのみ使う（画像には渡さない）。
        Document {
            final_url: String::from(final_url),
            title,
            dom,
            sheets,
            images: Vec::new(),
            image_refs: layout::ImageMap::new(),
            img_load: alloc::collections::BTreeMap::new(),
            loaded_by_url: alloc::collections::BTreeMap::new(),
            decoded_bytes: 0,
            serial: DOC_SERIAL.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
            post_result: false,
            encoding,
            refresh,
        }
    }

    /// レイアウト＋描画。ensure_font 済みであること。
    /// レイアウトは CSS px（css_width）・ラスタライズは物理 px
    /// （×scale。HiDPI 対応——文字は物理解像度でシャープに描く）。
    /// Frame のピクセル・リンク領域は物理 px。
    pub fn render(&mut self, doc: &Document, css_width: u32, scale: f32) -> Frame {
        let page = self.layout_page(doc, css_width, scale);
        let height = page.height.min(paint::MAX_PAGE_HEIGHT_PX);
        let pixels = self.paint_band(&page, 0, height);
        Frame {
            pixels,
            width: page.width,
            height,
            truncated: page.truncated || page.height > paint::MAX_PAGE_HEIGHT_PX,
            links: page.links,
            videos: page.videos,
            image_areas: page.image_areas,
        }
    }

    /// スタイル解決・レイアウト・ディスプレイリストまで（画素は描かない——architecture/01 §8）。
    /// レイアウトは CSS px・ディスプレイリストと領域は倍率を掛けた物理 px。
    pub fn layout_page(&mut self, doc: &Document, css_width: u32, scale: f32) -> Page {
        let font = self
            .font
            .as_mut()
            .expect("ensure_font を先に呼ぶこと（shell 起動時）");
        let scale = if scale.is_finite() && scale > 0.1 {
            scale
        } else {
            1.0
        };
        // カスケード順: UA → 文書順（契約）。compute は所有スライスを
        // 取るため文書シートを複製して並べる
        let all: Vec<css::Stylesheet> = core::iter::once(style::ua_stylesheet())
            .chain(doc.sheets.iter().map(clone_sheet))
            .collect();
        let styles = style::compute(&doc.dom, &all);
        // 取得失敗ノードは placeholder でなく alt へ（architecture/01 §9・旧契約の保存）
        let failed: layout::FailedImages = doc
            .img_load
            .iter()
            .filter(|(_, s)| **s == ImgLoadState::Failed)
            .map(|(k, _)| *k)
            .collect();
        let tree = layout::layout(
            &doc.dom,
            &styles,
            css_width as f32,
            font,
            &doc.image_refs,
            &failed,
        );
        let mut list = paint::build_display_list(&tree);
        if scale != 1.0 {
            scale_display_list(&mut list, scale);
        }
        let width_px = ((css_width as f32) * scale) as u32;
        // 高さは全ページ描画（paint::rasterize）と同じ丸め＝切り上げ・最低 1
        let wanted = (tree.height * scale).max(1.0);
        let wanted = if wanted >= MAX_LAYOUT_HEIGHT_PX as f32 {
            MAX_LAYOUT_HEIGHT_PX + 1
        } else {
            let i = wanted as u32;
            if wanted > i as f32 { i + 1 } else { i }
        };
        let anchors = collect_anchors(doc, &tree);
        let mut links = collect_links(doc, &tree, &anchors);
        let mut videos = collect_videos(doc, &tree);
        // 未取得画像（store=None のプレースホルダ）の hit 領域を収集（architecture/01 §9）
        let mut image_areas: Vec<ImageArea> = tree
            .images
            .iter()
            .filter(|i| i.store.is_none())
            .map(|i| ImageArea {
                rect: i.rect,
                node: i.node,
            })
            .collect();
        let mut controls: Vec<ControlArea> = tree
            .controls
            .iter()
            .map(|c| ControlArea {
                rect: c.rect,
                node: c.node,
                doc: doc.serial,
                kind: c.kind,
            })
            .collect();
        if scale != 1.0 {
            for l in &mut links {
                l.rect = scale_rect(l.rect, scale);
                // anchor_y は CSS px で載っているので rect と同じ場所で physical 化（architecture/01 観察-1）
                if let Some(y) = &mut l.anchor_y {
                    *y *= scale;
                }
            }
            for v in &mut videos {
                v.rect = scale_rect(v.rect, scale);
            }
            for a in &mut image_areas {
                a.rect = scale_rect(a.rect, scale);
            }
            for c in &mut controls {
                c.rect = scale_rect(c.rect, scale);
            }
        }
        Page {
            list,
            width: width_px.max(1),
            height: wanted.min(MAX_LAYOUT_HEIGHT_PX),
            links,
            videos,
            image_areas,
            controls,
            truncated: wanted > MAX_LAYOUT_HEIGHT_PX,
            doc: doc.serial,
            images: doc.images.clone(),
        }
    }

    /// `page` のページ座標 `y0` から高さ `height` の帯を RGBA（`page.width × height × 4`）に描く。
    /// ページの下にはみ出した分は白。画像は `page` が持つ写しから読む（Document は要らない）。
    /// 全ページを描いて切り出したものと画素単位で一致する（architecture/01 §6）。フォントは
    /// この Engine のもの（同じフォントなら別の Engine で描いても同じ画素になる）。
    pub fn paint_band(&mut self, page: &Page, y0: u32, height: u32) -> Vec<u8> {
        let font = self
            .font
            .as_mut()
            .expect("ensure_font を先に呼ぶこと（shell 起動時）");
        paint::rasterize_band(&page.list, page.width, y0, height, font, &page.images)
    }

    /// [`Engine::paint_band`] を呼び手のバッファ（`page.width × height × 4` バイト）へ描く。
    /// 長さが合わなければ何も描かず false（Android の direct ByteBuffer へ直接描く用）。
    pub fn paint_band_into(
        &mut self,
        page: &Page,
        y0: u32,
        height: u32,
        out: &mut [u8],
    ) -> bool {
        let font = self
            .font
            .as_mut()
            .expect("ensure_font を先に呼ぶこと（shell 起動時）");
        paint::rasterize_band_into(&page.list, page.width, y0, height, font, &page.images, out)
    }

    /// 単一の未取得画像ノード（`<img src>` または `<video poster>`）を取得・
    /// デコードして Document 画像ストアへ載せる（architecture/01 §9）。成功で true。
    /// 試行済み（Loaded/Failed）は再試行せず結果を返す。試行上限・デコード
    /// 総量の会計を尊重する。font 不要ゆえ ensure_font 前でも呼べる。
    pub fn load_image(
        &self,
        doc: &mut Document,
        node_index: usize,
        net: &dyn Net,
    ) -> bool {
        load_one(doc, node_index, net)
    }

    /// 全 `<img>`/`<video poster>` を取得（ユーザーが「全画像を読む」を選んだ
    /// とき——§1.2② 細粒度制御）。会計上限（試行数・総バイト）は尊重する。
    pub fn load_all_images(&self, doc: &mut Document, net: &dyn Net) {
        for node in collect_image_nodes(&doc.dom) {
            load_one(doc, node, net);
        }
    }

    /// パース済み DOM から画像候補を **fetch せず** 列挙する（roadmap/22 §3 の
    /// pre-fetch manifest）。`load_all_images` と同じ img/video ノードを走査するが
    /// 取得も Document 変更もしない read-only getter。`img_raw_source` と同じ可否
    /// 判定（data:/javascript:/空/src 無しを除外）を共有し、`doc.final_url` を基底に
    /// 絶対化できた候補のみ返す（解決不能は列挙しない＝取得もできないため）。
    /// 取得試行の有無（`doc.img_load`）には依らず全候補を列挙する（ポリシー評価は
    /// shell 側の責務）。
    pub fn image_manifest(&self, doc: &Document) -> Vec<ResourceCandidate> {
        let base = Url::parse(&doc.final_url);
        let mut out = Vec::new();
        for node in collect_image_nodes(&doc.dom) {
            let Some(raw) = img_raw_source(&doc.dom, node) else {
                continue; // fetch 対象でない（src 無し・data: 等）
            };
            let Some(base) = &base else {
                continue; // 基底が不正なら絶対化できない
            };
            let Some(url) = base.resolve(&encode_query_in(raw.trim_start(), doc.encoding)) else {
                continue; // 解決不能は取得もできないため候補にしない
            };
            out.push(ResourceCandidate {
                kind: ResourceKind::Image,
                node,
                url: alloc::string::ToString::to_string(&url),
            });
        }
        out
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

fn scale_rect(r: Rect, s: f32) -> Rect {
    Rect {
        x: r.x * s,
        y: r.y * s,
        w: r.w * s,
        h: r.h * s,
    }
}

/// display list を物理解像度へ拡大（座標・サイズとも）
fn scale_display_list(list: &mut paint::DisplayList, s: f32) {
    for item in &mut list.items {
        match item {
            paint::DisplayItem::Rect { rect, .. } => *rect = scale_rect(*rect, s),
            paint::DisplayItem::Text {
                x, baseline, size, ..
            } => {
                *x *= s;
                *baseline *= s;
                *size *= s;
            }
            paint::DisplayItem::Image { rect, .. } => *rect = scale_rect(*rect, s),
        }
    }
}

/// css::Stylesheet は Clone 非導出のため手動複製
fn clone_sheet(s: &css::Stylesheet) -> css::Stylesheet {
    // パース済み構造の再構築（rules を素直にコピー）
    css::Stylesheet {
        rules: s
            .rules
            .iter()
            .map(|r| css::Rule {
                selectors: r
                    .selectors
                    .iter()
                    .map(|sel| css::Selector {
                        compounds: sel
                            .compounds
                            .iter()
                            .map(|c| css::Compound {
                                tag: c.tag.clone(),
                                id: c.id.clone(),
                                classes: c.classes.clone(),
                            })
                            .collect(),
                    })
                    .collect(),
                declarations: r
                    .declarations
                    .iter()
                    .map(|d| css::Declaration {
                        name: d.name.clone(),
                        value: d.value.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn extract_title(dom: &Dom, fallback: &str) -> String {
    if let Some(t) = dom.find_first("title") {
        let text = dom.text_content(t);
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return String::from(trimmed);
        }
    }
    String::from(fallback)
}

/// 文書順に <style> と <link rel=stylesheet> を回収（契約）。
/// link の取得失敗・非 CSS 応答はそのシートを無視して継続。
fn collect_sheets(
    dom: &Dom,
    base_url: &str,
    net: Option<&dyn Net>,
    enc: charsetmin::Encoding,
) -> Vec<css::Stylesheet> {
    let base = Url::parse(base_url);
    let mut sheets = Vec::new();
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if let NodeKind::Element(el) = &dom.node(id).kind {
            match el.name.as_str() {
                "style" => {
                    let text = dom.text_content(id);
                    if !text.trim().is_empty() {
                        sheets.push(css::parse_stylesheet(&text));
                    }
                }
                "link" => {
                    let is_sheet = el
                        .attr("rel")
                        .map(|r| {
                            r.to_ascii_lowercase().contains("stylesheet")
                        })
                        .unwrap_or(false);
                    if is_sheet {
                        if let (Some(net), Some(base), Some(href)) =
                            (net, base.as_ref(), el.attr("href"))
                        {
                            if let Some(abs) = base.resolve(&encode_query_in(href, enc)) {
                                // 要求を起こした文書＝この文書（Referer・SameSite・architecture/02 §6.6
                                // §3・§3.1。送るかは Net の規則）。トップレベルの移動ではない
                                let referrer = alloc::string::ToString::to_string(base);
                                let abs = alloc::string::ToString::to_string(&abs);
                                if let Ok(res) = net.fetch_request(&hal::Request {
                                    url: &abs,
                                    initiator: Some(&referrer),
                                    top_level: false,
                                    post: None,
                                    redirected_from: None,
                                }) {
                                    let text =
                                        String::from_utf8_lossy(&res.body);
                                    sheets.push(css::parse_stylesheet(&text));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    sheets
}

/// ASCII 大文字小文字を無視した前方一致（scheme 判定用）
fn starts_with_ignore_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len()
        && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// 遅延取得の本体（architecture/01 §9）。node_index の `<img src>`/`<video poster>` を
/// 取得・デコードして Document ストアへ載せ、会計を更新する。成功で true。
///
/// - **URL 単位 dedup**（M2）: 同一絶対 URL は 1 回だけ fetch/decode。既取得
///   URL を指す別ノードは store を共有して ref を張り直すのみ（再 fetch なし）。
/// - node の試行済み（img_load）は再解決せず即結果を返す。
/// - ユニーク URL 試行上限 MAX_IMAGE_FETCHES（loaded_by_url.len）到達で新規
///   URL は記録せず false（失敗 URL も枠を占める＝帯域濫用防止）。
/// - 取得対象でない（src 無し・data:/javascript:・非 img/video）は記録せず false。
///   ＝layout が placeholder にしないノード（`inline.rs::is_lazy_img_src` と
///   **同一の可否判定**を共有する契約——両者はドリフトさせない）。
/// - **fetch 対象だが URL 解決不能**なノード（placeholder にはなる）は `Failed`
///   記録＝render で alt へ落とす（旧 eager 契約の保存・無反応 placeholder 回避）。
/// - デコード総量超過はデコードしたが破棄し失敗（`None`）記録。
fn load_one(doc: &mut Document, node_index: usize, net: &dyn Net) -> bool {
    if let Some(st) = doc.img_load.get(&node_index) {
        return *st == ImgLoadState::Loaded;
    }
    let Some(raw) = img_raw_source(&doc.dom, node_index) else {
        return false; // fetch 対象でない（layout も placeholder にしない）
    };
    // 基底で絶対化。解決不能は placeholder 固着を避け Failed 記録→alt へ
    let resolved = Url::parse(&doc.final_url)
        .and_then(|base| base.resolve(&encode_query_in(raw.trim_start(), doc.encoding)))
        .map(|u| alloc::string::ToString::to_string(&u));
    let Some(url) = resolved else {
        doc.img_load.insert(node_index, ImgLoadState::Failed);
        return false;
    };
    // URL 単位の会計を引く（Some(store)=既取得 / None=既失敗 / 未取得=まだ無い）
    let outcome: Option<usize> = match doc.loaded_by_url.get(&url).copied() {
        Some(cached) => cached, // 既試行 URL: 再 fetch しない（dedup）
        None => {
            if doc.loaded_by_url.len() >= MAX_IMAGE_FETCHES {
                return false; // ユニーク URL 上限（記録しない＝上限を超えない）
            }
            let mut got: Option<usize> = None;
            // 要求を起こした文書＝この文書（Referer・SameSite。トップレベルの移動ではない）
            if let Ok(res) = net.fetch_request(&hal::Request {
                url: &url,
                initiator: Some(&doc.final_url),
                top_level: false,
                post: None,
                redirected_from: None,
            }) {
                if let Some(img) = imagedec::decode(&res.body) {
                    let next = doc.decoded_bytes.saturating_add(img.byte_len());
                    if next <= MAX_DECODED_IMAGE_BYTES {
                        doc.decoded_bytes = next;
                        doc.images.push(Arc::new(img));
                        got = Some(doc.images.len() - 1);
                    }
                    // 総量超過はデコードしたが破棄＝None 記録（再試行しない）
                }
            }
            doc.loaded_by_url.insert(url, got);
            got
        }
    };
    match outcome {
        Some(store) => {
            let (w, h) = (doc.images[store].width, doc.images[store].height);
            doc.image_refs
                .insert(node_index, layout::ImageRef { store, width: w, height: h });
            doc.img_load.insert(node_index, ImgLoadState::Loaded);
            true
        }
        None => {
            doc.img_load.insert(node_index, ImgLoadState::Failed);
            false
        }
    }
}

/// node_index の fetch 可能な生 src（`<img src>` / `<video poster>`）を返す
/// （絶対化前・architecture/01 §9）。data:/javascript:・空・src 無し・非 img/video は
/// None（fetch 対象外——data: の同一ホスト偽 fetch を resolve 前に弾く）。
/// **`layout::inline::is_lazy_img_src`（img が placeholder 化する条件）と同一の
/// 可否判定を共有する契約**——一方を変えたら他方も追随させること（判定が乖離
/// すると「placeholder なのに click で取得できない」等の不整合が起きる）。
fn img_raw_source(dom: &Dom, node_index: usize) -> Option<String> {
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if id.index() == node_index {
            let NodeKind::Element(el) = &dom.node(id).kind else {
                return None;
            };
            let raw = match el.name.as_str() {
                "img" => el.attr("src"),
                "video" => el.attr("poster"),
                _ => None,
            }?;
            let t = raw.trim_start();
            if t.is_empty()
                || starts_with_ignore_case(t, "data:")
                || starts_with_ignore_case(t, "javascript:")
            {
                return None;
            }
            return Some(String::from(raw));
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    None
}

/// 文書順に `<img>`・`<video>` の arena index を回収（load_all_images 用）。
/// フィルタ（src 有無・data:）は load_one に委ねる（video の poster 無しは
/// load_one が None 判定で無害にスキップ）。
fn collect_image_nodes(dom: &Dom) -> Vec<usize> {
    let mut out = Vec::new();
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if let NodeKind::Element(el) = &dom.node(id).kind {
            if el.name == "img" || el.name == "video" {
                out.push(id.index());
            }
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    out
}

/// 文書の中の URL の参照の **query の非 ASCII** を、文書の文字コードで percent-encode する
/// （URL Standard の URL parser の encoding・query state: 特別な scheme の query は文書の
/// 文字コードで「percent-encode after encoding」〔special-query percent-encode set・
/// 符号化できない文字は `%26%23N%3B`〕。path と fragment は UTF-8 のまま＝urlmin に任せる）。
/// UTF-8 の文書・query に非 ASCII が無い参照・特別でない scheme はそのまま返す
pub(crate) fn encode_query_in(
    reference: &str,
    enc: charsetmin::Encoding,
) -> alloc::borrow::Cow<'_, str> {
    use alloc::borrow::Cow;
    let enc = enc.output();
    if enc == charsetmin::Encoding::Utf8 || reference.is_ascii() {
        return Cow::Borrowed(reference);
    }
    // 参照に scheme があれば、特別な scheme だけ（mailto: などの query は UTF-8）
    let t = reference.trim_start();
    if let Some(colon) = t.find(':') {
        let scheme = &t[..colon];
        let is_scheme = scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if is_scheme
            && !["http", "https", "file", "ws", "wss", "ftp"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
        {
            return Cow::Borrowed(reference);
        }
    }
    // query＝最初の `?` から（その前に `#` があれば query は無い）最初の `#` まで
    let Some(q) = reference.find('?') else {
        return Cow::Borrowed(reference);
    };
    if reference[..q].contains('#') {
        return Cow::Borrowed(reference);
    }
    let end = reference[q..].find('#').map_or(reference.len(), |f| q + f);
    let query = &reference[q..end];
    if query.is_ascii() {
        return Cow::Borrowed(reference);
    }
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(reference.len() * 3);
    out.push_str(&reference[..q]);
    for c in query.chars() {
        if c.is_ascii() {
            // ASCII は素のまま: C0・空白・DEL は urlmin が encode する。`"`・`<`・`>`・`'` は
            // special-query set に入るが urlmin は encode しない（UTF-8 の文書でも同じ既存の差・
            // 04_backlog「標準適合の残り」）
            out.push(c);
            continue;
        }
        let mut bytes = Vec::new();
        if !charsetmin::encode_char(c, enc, &mut bytes) {
            // 符号化できない
            out.push_str("%26%23");
            out.push_str(&alloc::format!("{}", c as u32));
            out.push_str("%3B");
            continue;
        }
        for b in bytes {
            // special-query percent-encode set（C0・空白・`"`・`#`・`<`・`>`・`'`・0x7F 超）
            if !(0x21..=0x7E).contains(&b) || matches!(b, b'"' | b'#' | b'<' | b'>' | b'\'') {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0xF) as usize] as char);
            } else {
                out.push(b as char);
            }
        }
    }
    out.push_str(&reference[end..]);
    Cow::Owned(out)
}

/// href を基底で絶対化（fragment のみ等は None＝無視。契約）。query は文書の文字コードで
/// （[`encode_query_in`]）
fn resolve_href(base: &Option<Url>, href: &str, enc: charsetmin::Encoding) -> Option<String> {
    let href = &*encode_query_in(href, enc);
    match base {
        Some(b) => b.resolve(href).map(|u| alloc::string::ToString::to_string(&u)),
        // about: ページ等は絶対 URL のみ受ける
        None => Url::parse(href).map(|u| alloc::string::ToString::to_string(&u)),
    }
}

/// リンク領域の分類（architecture/01）: `#foo`（pure fragment）は同一ページアンカー＝目標 Y を
/// `anchor_y` に載せる（アンカー未登録/ bare `#` は None＝スキップ）。それ以外は従来どおり
/// `resolve_href`（fragment は urlmin が落とす）で絶対化し `anchor_y=None` の navigate リンク。
///
/// **内部生成ページの `about:` リンク**（基底がパース不能なページ）は `resolve_href` では絶対化
/// できないため verbatim に通す（architecture/01 §7）。`urlmin::Url::parse` は `://` を要求するので
/// `about:egress` は基底としてパースできず、そのまま放置すると shell が自前生成した内部ページの
/// 決定リンク（`about:egress/allow` 等）が**リンクごと消える**。
fn make_link(
    rect: Rect,
    raw_href: &str,
    base: &Option<Url>,
    final_url: &str,
    anchors: &[(String, f32)],
    enc: charsetmin::Encoding,
) -> Option<LinkArea> {
    if let Some(name) = raw_href.strip_prefix('#') {
        // 同一ページアンカー。名前を引く（空 / 未登録は None＝スキップ）
        let y = anchors.iter().find(|(n, _)| n == name).map(|(_, y)| *y)?;
        // href は未使用（shell は anchor_y を読み、Android は anchor_y.is_some() で除外）。
        // Android フィルタ判定と debug 可視性のため現ページ URL を素直に載せる。
        // 内部生成ページ（final_url が `about:` でパース不能）は生の final_url（fragment を除く）を
        // 載せる（navigate リンクの `about:` の扱いと対称・T-25）。それ以外のパース不能は落とす。
        let href = match base {
            Some(b) => alloc::string::ToString::to_string(b),
            None if final_url.starts_with("about:") => {
                String::from(final_url.split('#').next().unwrap_or(final_url))
            }
            None => return None,
        };
        return Some(LinkArea {
            rect,
            href,
            anchor_y: Some(y),
        });
    }
    let abs = match resolve_href(base, raw_href, enc) {
        Some(a) => a,
        // 内部生成ページ（基底パース不能）の `about:` リンクだけ verbatim に通す。
        // **`about:` 前置に限定**するのは architecture/01 の「辿るのは http/https/file のみ」
        // 契約を壊さないため（無条件に通すと空 href・`javascript:`・`mailto:` まで載る）。
        None if base.is_none() && raw_href.trim().starts_with("about:") => {
            alloc::string::String::from(raw_href.trim())
        }
        None => return None,
    };
    Some(LinkArea {
        rect,
        href: abs,
        anchor_y: None,
    })
}

/// run・画像・動画のリンク anchor（arena index）→ LinkArea（navigate or 同一ページアンカー）。
fn collect_links(
    doc: &Document,
    tree: &layout::LayoutTree,
    anchors: &[(String, f32)],
) -> Vec<LinkArea> {
    let base = Url::parse(&doc.final_url);
    let mut out = Vec::new();
    for run in &tree.runs {
        let Some(anchor_idx) = run.link else { continue };
        // arena index から要素を引く（NodeId は index 経由でしか作れない
        // ため、runs 側の index を信頼して走査で解決する）
        let Some(href) = find_href(&doc.dom, anchor_idx) else {
            continue;
        };
        if let Some(la) = make_link(run.rect, &href, &base, &doc.final_url, anchors, doc.encoding) {
            out.push(la);
        }
    }
    // リンク内画像（<a><img></a>）もリンク領域を持つ（architecture/01）
    for img in &tree.images {
        let Some(anchor_idx) = img.link else { continue };
        let Some(href) = find_href(&doc.dom, anchor_idx) else {
            continue;
        };
        if let Some(la) = make_link(img.rect, &href, &base, &doc.final_url, anchors, doc.encoding) {
            out.push(la);
        }
    }
    // リンク内動画（<a><video></a>）もリンク領域を持つ（roadmap/03）。
    // 動画矩形はプラットフォームサーフェスが重なるが、poster/プレースホルダ
    // 上のクリックは shell がヒットテストで遷移に使える。
    for v in &tree.videos {
        let Some(anchor_idx) = v.link else { continue };
        let Some(href) = find_href(&doc.dom, anchor_idx) else {
            continue;
        };
        if let Some(la) = make_link(v.rect, &href, &base, &doc.final_url, anchors, doc.encoding) {
            out.push(la);
        }
    }
    out
}

/// id 属性・`<a name>` を持つ要素 → ページ Y（CSS px）の対応（architecture/01 §2.1）。
/// 同名は先勝ち。box を持たない空 `<a>`・非 `<a>` インライン id は未解決（載せない）。
fn collect_anchors(doc: &Document, tree: &layout::LayoutTree) -> Vec<(String, f32)> {
    let dom = &doc.dom;
    let mut out: Vec<(String, f32)> = Vec::new();
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if let NodeKind::Element(el) = &dom.node(id).kind {
            let idx = id.index();
            if let Some(v) = el.attr("id") {
                if !v.is_empty() {
                    if let Some(y) = box_y(tree, idx) {
                        out.push((String::from(v), y));
                    }
                }
            }
            // <a name>（id と同値でなければ）も同一ページアンカー対象
            if el.name == "a" {
                if let Some(v) = el.attr("name") {
                    if !v.is_empty() && el.attr("id") != Some(v) {
                        if let Some(y) = box_y(tree, idx) {
                            out.push((String::from(v), y));
                        }
                    }
                }
            }
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    out
}

/// arena index の要素のページ Y（CSS px）。box（block/img/video）優先、無ければ最近傍 `<a>`
/// が idx の最初の run（内容つき `<a name>`/`<a id>` をカバー・architecture/01 §2.1）。
fn box_y(tree: &layout::LayoutTree, idx: usize) -> Option<f32> {
    if let Some(b) = tree.blocks.iter().find(|b| b.node == idx) {
        return Some(b.border_rect.y);
    }
    if let Some(i) = tree.images.iter().find(|i| i.node == idx) {
        return Some(i.rect.y);
    }
    if let Some(v) = tree.videos.iter().find(|v| v.node == idx) {
        return Some(v.rect.y);
    }
    tree.runs
        .iter()
        .find(|r| r.link == Some(idx))
        .map(|r| r.rect.y)
}

/// tree.videos → VideoArea（src/poster の絶対 URL 解決）。roadmap/03 §3.3。
/// src が解決できない video は出力に含めない（寛容）。
fn collect_videos(doc: &Document, tree: &layout::LayoutTree) -> Vec<VideoArea> {
    let base = Url::parse(&doc.final_url);
    let mut out = Vec::new();
    for v in &tree.videos {
        // src と poster を 1 回の DOM 走査で取る（低速機での per-video
        // 二重走査を避ける——レビュー Minor2）
        let (src, poster_raw) = find_video_media(&doc.dom, v.node);
        let Some(src) = src else { continue };
        let Some(abs_src) = resolve_href(&base, &src, doc.encoding) else {
            continue;
        };
        let poster = poster_raw.and_then(|p| resolve_href(&base, &p, doc.encoding));
        out.push(VideoArea {
            rect: v.rect,
            src: abs_src,
            poster,
        });
    }
    out
}

/// video 要素の (再生元 src, poster) を 1 走査で取得。
/// src ＝ `<video src>` 属性、無ければ src を持つ最初の子 `<source>`
/// （`<source>` は void ゆえ video の直下子——html/tree.rs）。
/// poster ＝ `<video poster>` 属性（無ければ None）。
fn find_video_media(
    dom: &Dom,
    video_index: usize,
) -> (Option<String>, Option<String>) {
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if id.index() == video_index {
            if let NodeKind::Element(el) = &dom.node(id).kind {
                let poster = el.attr("poster").map(String::from);
                let src = el.attr("src").map(String::from).or_else(|| {
                    // src を持つ最初の子 <source>
                    for &c in dom.children(id) {
                        if let NodeKind::Element(ce) = &dom.node(c).kind {
                            if ce.name == "source" {
                                if let Some(s) = ce.attr("src") {
                                    return Some(String::from(s));
                                }
                            }
                        }
                    }
                    None
                });
                return (src, poster);
            }
            return (None, None);
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    (None, None)
}

/// arena index の要素の指定属性を取得（明示スタック走査。find_href の一般形）
fn find_attr(dom: &Dom, target_index: usize, name: &str) -> Option<String> {
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if id.index() == target_index {
            if let NodeKind::Element(el) = &dom.node(id).kind {
                return el.attr(name).map(String::from);
            }
            return None;
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    None
}

/// arena index の要素の href を取得（find_attr の特化・明示スタック走査）
fn find_href(dom: &Dom, target_index: usize) -> Option<String> {
    find_attr(dom, target_index, "href")
}

/// 内部生成 HTML 用のエスケープ（shell のエラーページ・about: ページ用）
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hal::Response;
    use std::cell::RefCell;

    /// 決め打ち応答の MockNet（fetch 履歴を記録）
    struct MockNet {
        pages: Vec<(&'static str, &'static str, &'static str)>, // url, ct, body
        log: RefCell<Vec<String>>,
    }

    impl Net for MockNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            self.log.borrow_mut().push(String::from(url));
            for (u, ct, body) in &self.pages {
                if *u == url {
                    return Ok(Response {
                        body: body.as_bytes().to_vec(),
                        final_url: String::from(url),
                        content_type: Some(String::from(*ct)),
                        post_result: false,
                    });
                }
            }
            Err(NetError::Dns)
        }
    }

    /// 参照元を記録する Net（Referer・SameSite の配線・architecture/02 §6.6）
    #[allow(clippy::type_complexity)]
    struct RefNet {
        log: RefCell<Vec<(String, Option<String>)>>,
        /// (url, top_level, POST の body)
        kinds: RefCell<Vec<(String, bool, Option<Vec<u8>>)>>,
    }
    impl Net for RefNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            self.fetch_from(url, None)
        }
        fn fetch_request(&self, r: &hal::Request<'_>) -> Result<Response, NetError> {
            self.kinds.borrow_mut().push((String::from(r.url), r.top_level, r.post.map(|(b, _)| b.to_vec())));
            let mut res = self.fetch_from(r.url, r.initiator)?;
            res.post_result = r.post.is_some();
            Ok(res)
        }
        fn fetch_from(&self, url: &str, referrer: Option<&str>) -> Result<Response, NetError> {
            self.log.borrow_mut().push((String::from(url), referrer.map(String::from)));
            let (ct, body) = if url.ends_with(".css") {
                ("text/css", "p{color:red}")
            } else {
                ("text/html", "<link rel=stylesheet href=s.css><p>x</p>")
            };
            Ok(Response {
                body: body.as_bytes().to_vec(),
                final_url: String::from(url),
                content_type: Some(String::from(ct)),
                post_result: false,
            })
        }
    }

    /// `load_from` は参照元を本体の取得へ、文書の CSS は文書の最終 URL を参照元にして渡す
    #[test]
    fn load_from_passes_referrer_and_css_uses_document_url() {
        let net = RefNet { log: RefCell::new(Vec::new()), kinds: RefCell::new(Vec::new()) };
        let mut e = Engine::new();
        e.load_from("https://ex.jp/dir/p", Some("https://prev.jp/x"), &net).unwrap();
        e.load("https://ex.jp/dir/q", &net).unwrap();
        assert_eq!(
            *net.log.borrow(),
            alloc::vec![
                (String::from("https://ex.jp/dir/p"), Some(String::from("https://prev.jp/x"))),
                (String::from("https://ex.jp/dir/s.css"), Some(String::from("https://ex.jp/dir/p"))),
                (String::from("https://ex.jp/dir/q"), None),
                (String::from("https://ex.jp/dir/s.css"), Some(String::from("https://ex.jp/dir/q"))),
            ]
        );
    }

    /// 文書は top_level・CSS は top_level でない（SameSite の Lax を別サイトの CSS に送らない）。
    /// POST の結果の文書には印が付く
    #[test]
    fn load_request_marks_post_result_and_subresources_are_not_top_level() {
        let net = RefNet { log: RefCell::new(Vec::new()), kinds: RefCell::new(Vec::new()) };
        let mut e = Engine::new();
        let req = hal::Request {
            url: "https://ex.jp/dir/p",
            initiator: Some("https://ex.jp/f"),
            top_level: true,
            post: Some((b"u=a", FORM_URLENCODED)),
            redirected_from: None,
        };
        let d = e.load_request(&req, &net).unwrap();
        assert!(d.post_result);
        assert!(!e.load("https://ex.jp/dir/q", &net).unwrap().post_result);
        assert_eq!(
            *net.kinds.borrow(),
            alloc::vec![
                (String::from("https://ex.jp/dir/p"), true, Some(b"u=a".to_vec())),
                (String::from("https://ex.jp/dir/s.css"), false, None),
                (String::from("https://ex.jp/dir/q"), true, None),
                (String::from("https://ex.jp/dir/s.css"), false, None),
            ]
        );
    }

    fn load_font_bytes() -> Option<Vec<u8>> {
        for p in [
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
        ] {
            if let Ok(d) = std::fs::read(p) {
                return Some(d);
            }
        }
        None
    }

    struct BytesFont(Vec<u8>);
    impl FontProvider for BytesFont {
        fn sans_font(&self) -> &[u8] {
            &self.0
        }
    }

    #[test]
    fn load_extracts_title_and_fetches_external_css_in_order() {
        let net = MockNet {
            pages: vec![
                (
                    "https://ex.jp/",
                    "text/html",
                    r#"<html><head><title> てすと </title>
                       <link rel="stylesheet" href="/a.css">
                       <style>p { color: red }</style></head>
                       <body><p>x</p></body></html>"#,
                ),
                ("https://ex.jp/a.css", "text/css", "p { color: blue }"),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        assert_eq!(doc.title, "てすと");
        // link（先）→ style（後）の文書順で 2 シート
        assert_eq!(doc.sheets.len(), 2);
        assert!(net.log.borrow().contains(&String::from("https://ex.jp/a.css")));
    }

    #[test]
    fn broken_css_link_ignored() {
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/",
                "text/html",
                r#"<link rel="stylesheet" href="/missing.css"><p>x</p>"#,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        assert_eq!(doc.sheets.len(), 0); // 失敗は無視して継続（契約）
    }

    #[test]
    fn text_plain_wrapped_as_pre() {
        let net = MockNet {
            pages: vec![("https://ex.jp/t.txt", "text/plain", "a < b & c")],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/t.txt", &net).unwrap();
        let pre = doc.dom.find_first("pre").unwrap();
        assert_eq!(doc.dom.text_content(pre), "a < b & c");
    }

    #[test]
    fn unsupported_content_type_is_error() {
        let net = MockNet {
            pages: vec![("https://ex.jp/x.png", "image/png", "....")],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        assert!(matches!(
            e.load("https://ex.jp/x.png", &net),
            Err(LoadError::UnsupportedContent(_))
        ));
    }

    /// 文書の中の URL の query は文書の文字コードで（URL Standard の URL parser・T-34）
    #[test]
    fn query_is_encoded_in_document_encoding() {
        use charsetmin::Encoding::{EucJp, ShiftJis, Utf16Le, Utf8};
        let q = |r: &str, e| String::from(&*encode_query_in(r, e));
        // query の非 ASCII だけを文書の文字コードで。path と fragment は UTF-8（urlmin が encode）
        assert_eq!(q("/日本?q=日本&a=b#日本", ShiftJis), "/日本?q=%93%FA%96{&a=b#日本");
        assert_eq!(q("?q=あ", EucJp), "?q=%A4%A2");
        // 符号化できない文字は %26%23N%3B。trail が ASCII でも special-query set の外は素のまま
        // （「本」＝0x96 0x7B の `{` も。フォームの urlencoded と違い、URL の query は `{` を encode しない）
        assert_eq!(q("?q=😀表", ShiftJis), "?q=%26%23128512%3B%95\\");
        assert_eq!(q("?q=ソ", ShiftJis), "?q=%83\\");
        // UTF-8・UTF-16 の文書・query の無い参照・fragment の中の `?`・特別でない scheme はそのまま
        assert_eq!(q("?q=あ", Utf8), "?q=あ");
        assert_eq!(q("?q=あ", Utf16Le), "?q=あ");
        assert_eq!(q("/あ#x?y=あ", ShiftJis), "/あ#x?y=あ");
        assert_eq!(q("mailto:a@b?subject=あ", ShiftJis), "mailto:a@b?subject=あ");
        assert_eq!(q("HTTP://ex.jp/?q=あ", ShiftJis), "HTTP://ex.jp/?q=%82%A0");
    }

    /// Shift_JIS の文書のリンク・画像の URL は query を文書の文字コードで（URL Standard）
    #[test]
    fn shift_jis_document_resolves_query_in_its_encoding() {
        let mut e = Engine::new();
        let src = charsetmin::encode_html(
            r#"<a href="/s?q=日本">x</a><img src="/i?n=あ">"#,
            charsetmin::Encoding::ShiftJis,
        );
        let d = e.build_document(&src, "http://ex.jp/p", None, Charset::Detect(Some("text/html; charset=Shift_JIS")));
        assert_eq!(
            resolve_href(&Url::parse(&d.final_url), "/s?q=日本", d.encoding).as_deref(),
            Some("http://ex.jp/s?q=%93%FA%96{")
        );
        let urls: Vec<String> = e.image_manifest(&d).into_iter().map(|c| c.url).collect();
        assert_eq!(urls, ["http://ex.jp/i?n=%82%A0"]);
    }

    /// `<meta http-equiv=refresh>` は同じ移動の中で辿る（T-37・HTML §4.2.5.3）
    #[test]
    fn load_request_follows_meta_refresh_within_limits() {
        /// (url, initiator, redirected_from)
        type Sent = Vec<(String, Option<String>, Option<String>)>;
        struct PageNet(RefCell<Sent>);
        impl Net for PageNet {
            fn fetch(&self, url: &str) -> Result<Response, NetError> {
                self.fetch_from(url, None)
            }
            fn fetch_request(&self, r: &hal::Request<'_>) -> Result<Response, NetError> {
                self.0.borrow_mut().push((String::from(r.url), r.initiator.map(String::from), r.redirected_from.map(String::from)));
                let body = match r.url {
                    // DuckDuckGo の中継と同じ形（noscript の中）
                    "https://ddg.test/l/?u=1" => {
                        "<noscript><meta http-equiv=\"refresh\" content=\"0;URL='https://ex.jp/a'\"></noscript>"
                    }
                    "https://ex.jp/a" => "<title>A</title>",
                    "https://loop.test/1" => "<meta http-equiv=refresh content='0;url=/2'>",
                    "https://loop.test/2" => "<meta http-equiv=refresh content='0;url=/1'>",
                    "https://slow.test/" => "<meta http-equiv=refresh content='30;url=/next'><title>S</title>",
                    "https://bad.test/" => "<meta http-equiv=refresh content='0;url=https://gone.test/'><title>B</title>",
                    _ => return Err(NetError::Io),
                };
                Ok(Response {
                    body: body.as_bytes().to_vec(),
                    final_url: String::from(r.url),
                    content_type: Some(String::from("text/html")),
                    post_result: r.post.is_some(),
                })
            }
            fn fetch_from(&self, url: &str, referrer: Option<&str>) -> Result<Response, NetError> {
                self.fetch_request(&hal::Request { url, initiator: referrer, top_level: true, post: None, redirected_from: None })
            }
        }
        let req = |url| hal::Request { url, initiator: None, top_level: true, post: None, redirected_from: None };
        let net = PageNet(RefCell::new(Vec::new()));
        let mut e = Engine::new();
        let d = e.load_request(&req("https://ddg.test/l/?u=1"), &net).unwrap();
        assert_eq!((d.final_url.as_str(), d.title.as_str()), ("https://ex.jp/a", "A"));
        assert_eq!(
            net.0.borrow()[1],
            (
                String::from("https://ex.jp/a"),
                Some(String::from("https://ddg.test/l/?u=1")),
                Some(String::from("https://ddg.test/l/?u=1"))
            ),
            "refresh の文書が要求を起こし、Net には redirect の hop として渡す（egress の分類）"
        );
        assert_eq!(net.0.borrow()[0].2, None, "最初の移動は redirect の hop ではない");
        // 輪は MAX_REFRESH_HOPS で断つ
        net.0.borrow_mut().clear();
        let d = e.load_request(&req("https://loop.test/1"), &net).unwrap();
        assert_eq!(net.0.borrow().len(), 1 + MAX_REFRESH_HOPS);
        // 上限で止めた文書も、CSS の無い中継のままにせず案内にする（3 回目のレビュー Minor-3）
        assert_eq!(d.title, "自動の移動ができませんでした");
        assert!(d.dom.text_content(d.dom.root()).contains("続きすぎる"));
        // 待ちの長いものは辿らない・行き先が取れなければ refresh の文書のまま
        let d = e.load_request(&req("https://slow.test/"), &net).unwrap();
        assert_eq!(d.title, "S");
        // 行き先が取れなければ、行き先へのリンクを置いた案内（白紙の中継で止まらない）
        let d = e.load_request(&req("https://bad.test/"), &net).unwrap();
        assert_eq!(d.title, "自動の移動ができませんでした");
        assert_eq!(d.final_url, "https://bad.test/");
        assert!(d.dom.text_content(d.dom.root()).contains("https://gone.test/"));
        // 案内のリンクは押せる（描いて Frame.links に載る。フォントが無い環境では描けないので省く）
        if let Some(bytes) = load_font_bytes() {
            e.ensure_font(&BytesFont(bytes)).unwrap();
            let frame = e.render(&d, 400, 1.0);
            assert!(frame.links.iter().any(|l| l.href == "https://gone.test/"), "{:?}", frame.links.len());
        }
        // POST の結果が refresh なら、辿った先は GET の文書（PRG）＝POST の結果の印は付かない
        let post = |url| hal::Request { url, initiator: None, top_level: true, post: Some((&b"a=1"[..], FORM_URLENCODED)), redirected_from: None };
        assert!(e.load_request(&post("https://ex.jp/a"), &net).unwrap().post_result);
        assert!(!e.load_request(&post("https://ddg.test/l/?u=1"), &net).unwrap().post_result);
        // 内部ページ（parse_html）は refresh を持たない
        let d = e.parse_html(b"<meta http-equiv=refresh content='0;url=http://ex.jp/'>", "about:x");
        assert_eq!(d.refresh, None);
    }

    /// Shift_JIS の文書の参照は、取得・表示のどの経路でも query を文書の文字コードで（T-34）。
    /// CSS・画像（manifest と取得の URL がバイトまで一致）・リンク（文字・画像・動画）・動画の src と poster
    #[test]
    fn shift_jis_document_encodes_query_on_every_path() {
        let src = charsetmin::encode_html(
            r#"<link rel=stylesheet href="/c.css?n=あ"><p><a href="/s?q=日本">t</a>
               <a href="/i?q=日本"><img src="/i?n=あ" width=10 height=10></a></p>
               <a href="/v?q=日本"><video src="/v?n=あ" poster="/p?n=あ" width=40 height=40></video></a>"#,
            charsetmin::Encoding::ShiftJis,
        );
        let net = RefNet { log: RefCell::new(Vec::new()), kinds: RefCell::new(Vec::new()) };
        let mut e = Engine::new();
        let ct = Some("text/html; charset=Shift_JIS");
        let mut d = e.build_document(&src, "http://ex.jp/p", Some(&net), Charset::Detect(ct));
        assert_eq!(net.log.borrow()[0].0, "http://ex.jp/c.css?n=%82%A0", "CSS");
        let manifest = e.image_manifest(&d);
        let mut urls: Vec<&str> = manifest.iter().map(|c| c.url.as_str()).collect();
        urls.sort();
        assert_eq!(urls, ["http://ex.jp/i?n=%82%A0", "http://ex.jp/p?n=%82%A0"]);
        // リンク・動画は layout が要る（画像は未取得の placeholder のうちに＝リンクの矩形がある）
        if let Some(bytes) = load_font_bytes() {
            e.ensure_font(&BytesFont(bytes)).unwrap();
            let page = e.layout_page(&d, 300, 1.0);
            let mut hrefs: Vec<&str> = page.links.iter().map(|l| l.href.as_str()).collect();
            hrefs.sort();
            hrefs.dedup();
            assert_eq!(
                hrefs,
                ["http://ex.jp/i?q=%93%FA%96{", "http://ex.jp/s?q=%93%FA%96{", "http://ex.jp/v?q=%93%FA%96{"]
            );
            assert_eq!(page.videos.len(), 1);
            assert_eq!(page.videos[0].src, "http://ex.jp/v?n=%82%A0");
            assert_eq!(page.videos[0].poster.as_deref(), Some("http://ex.jp/p?n=%82%A0"));
        } else {
            eprintln!("skip: フォント無し（リンク・動画）");
        }
        for c in &manifest {
            e.load_image(&mut d, c.node, &net);
            assert_eq!(net.log.borrow().last().unwrap().0, c.url, "取得の URL は manifest と同じ");
        }
    }

    /// 内部ページ（`about:`・基底としてパースできない）でも同一ページアンカーが効く（T-25）。
    #[test]
    fn internal_page_anchor_links_resolve() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let html = "<body><p><a href=\"#log\">ログへ</a></p>\
            <div style=\"margin-top:500px\" id=\"log\">ログ</div></body>";
        let doc = e.parse_html(html.as_bytes(), "about:network");
        let page = e.layout_page(&doc, 300, 1.0);
        let l = page.links.iter().find(|l| l.anchor_y.is_some()).expect("アンカーリンク");
        assert_eq!(l.href, "about:network");
        assert!(l.anchor_y.unwrap() > 400.0);
    }

    /// 8,192px を超えるページも帯なら最後まで描ける。render（全ページ）は従来どおり 8,192px で
    /// 切って truncated を立てる（architecture/01 §6）。帯は render の同じ行と一致する。
    #[test]
    fn page_taller_than_pixel_cap_paints_to_the_end_in_bands() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes.clone())).unwrap();
        let html = "<body style=\"margin:0\"><div style=\"height:0;margin:0 0 9000px 0\"></div>\
            <div style=\"margin:9000px 0 0 0;background-color:#00ff00\">末尾</div></body>";
        let doc = e.parse_html(html.as_bytes(), "https://ex.jp/");
        let page = e.layout_page(&doc, 200, 1.0);
        assert!(page.height > paint::MAX_PAGE_HEIGHT_PX, "高さ {}", page.height);
        assert!(!page.truncated);
        let band = e.paint_band(&page, page.height - 10, 20);
        assert_eq!(band.len(), 200 * 20 * 4);
        assert_eq!(&band[0..3], &[0, 0xFF, 0], "末尾の緑の箱が帯に描かれる");
        assert!(band[10 * 200 * 4..].iter().all(|&b| b == 0xFF), "ページの下は白");

        let frame = e.render(&doc, 200, 1.0);
        assert_eq!(frame.height, paint::MAX_PAGE_HEIGHT_PX);
        assert!(frame.truncated);
        let top = e.paint_band(&page, 100, 50);
        assert!(top == frame.pixels[100 * 800..150 * 800]);

        // Page だけで描ける: 同じフォントの別の Engine（shell の UI スレッド側）でも同じ画素
        let mut other = Engine::new();
        other.ensure_font(&BytesFont(bytes)).unwrap();
        drop(doc);
        assert!(other.paint_band(&page, 100, 50) == top);
    }

    #[test]
    fn render_produces_frame_with_absolute_links() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/dir/page",
                "text/html",
                r##"<body><p><a href="../top">戻る</a>
                   <a href="https://other.jp/">外部</a>
                   <a href="#frag">無視</a></p></body>"##,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/dir/page", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        assert_eq!(frame.width, 400);
        // HiDPI: scale=2 で物理幅・リンク座標が 2 倍
        let frame2 = e.render(&doc, 400, 2.0);
        assert_eq!(frame2.width, 800);
        assert!(frame2.height >= frame.height * 2 - 2);
        assert!(
            (frame2.links[0].rect.x - frame.links[0].rect.x * 2.0).abs() < 0.5
        );
        assert!(frame.height > 0);
        assert!(!frame.truncated);
        let hrefs: Vec<&str> =
            frame.links.iter().map(|l| l.href.as_str()).collect();
        assert!(hrefs.contains(&"https://ex.jp/top"));
        assert!(hrefs.contains(&"https://other.jp/"));
        // fragment のみは無視（契約）
        assert_eq!(frame.links.len(), 2);
        // ピクセルが白だけではない（テキストが描かれている）
        let nonwhite = frame
            .pixels
            .chunks_exact(4)
            .filter(|p| p[0] != 0xFF)
            .count();
        assert!(nonwhite > 10);
    }

    #[test]
    fn in_page_anchor_populates_anchor_y_and_scales() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/doc",
                "text/html",
                r##"<body><p><a href="#sec">節へ</a> <a href="#top">先頭</a>
                    <a href="#missing">無</a> <a href="#">bare</a></p>
                    <a name="top">アンカー</a><h2 id="sec">節</h2><p>本文</p></body>"##,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/doc", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);

        // #sec（h2 の id・block）と #top（<a name> 内容つき・run 経由）の 2 本だけ anchor_y を持つ。
        // #missing（未登録）と #（bare）は skip。全リンクが fragment ゆえ navigate リンクは 0。
        let anchors: Vec<f32> = frame.links.iter().filter_map(|l| l.anchor_y).collect();
        assert_eq!(anchors.len(), 2, "sec と top のみ解決");
        assert_eq!(frame.links.len(), 2, "missing/bare は載らない");
        assert!(anchors.iter().all(|y| y.is_finite() && *y >= 0.0));
        assert!((anchors[0] - anchors[1]).abs() > 0.01, "別要素ゆえ Y は異なる");

        // scale=2 で anchor_y も 2 倍（昇順に対応づけて比較）
        let frame2 = e.render(&doc, 400, 2.0);
        let mut a1 = anchors.clone();
        let mut a2: Vec<f32> = frame2.links.iter().filter_map(|l| l.anchor_y).collect();
        assert_eq!(a2.len(), 2);
        a1.sort_by(|x, y| x.partial_cmp(y).unwrap());
        a2.sort_by(|x, y| x.partial_cmp(y).unwrap());
        for (y1, y2) in a1.iter().zip(a2.iter()) {
            assert!((y2 - y1 * 2.0).abs() < 1.0, "anchor_y が scale 2 で 2 倍");
        }
    }

    #[test]
    fn cross_page_fragment_navigates_not_anchor() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/dir/page",
                "text/html",
                r##"<body><p><a href="other#foo">別ページ</a></p></body>"##,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/dir/page", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        assert_eq!(frame.links.len(), 1);
        // path#foo は fragment を落として navigate（anchor_y=None・href は path 解決先）
        assert!(frame.links[0].anchor_y.is_none());
        assert_eq!(frame.links[0].href, "https://ex.jp/dir/other");
    }

    /// バイナリボディ対応の MockNet（画像テスト用）
    struct BytesNet {
        pages: Vec<(&'static str, Vec<u8>)>,
        log: RefCell<Vec<String>>,
    }

    impl Net for BytesNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            self.log.borrow_mut().push(String::from(url));
            for (u, body) in &self.pages {
                if *u == url {
                    return Ok(Response {
                        body: body.clone(),
                        final_url: String::from(url),
                        content_type: None,
                        post_result: false,
                    });
                }
            }
            Err(NetError::Dns)
        }
    }

    const PNG_2X2: &[u8] = include_bytes!("../../imagedec/testdata/rgba_2x2.png");

    #[test]
    fn load_is_lazy_then_load_all_dedups_by_url() {
        // 遅延読込（architecture/01 §9）: load 単体では画像を取得しない。
        // load_all_images は **URL 単位 dedup**（同一 URL は 1 回だけ fetch）。
        let html_body = br#"<html><body>
            <img src="/a.png"><img src="a.png"><img src="/broken.png">
            </body></html>"#;
        let net = BytesNet {
            pages: vec![
                ("https://ex.jp/", html_body.to_vec()),
                ("https://ex.jp/a.png", PNG_2X2.to_vec()),
                ("https://ex.jp/broken.png", b"not an image".to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let mut doc = e.load("https://ex.jp/", &net).unwrap();
        // load 時は取得しない（画像 URL は log に無い＝文書本体のみ）
        assert!(doc.images.is_empty());
        assert!(doc.image_refs.is_empty());
        assert_eq!(net.log.borrow().len(), 1);

        e.load_all_images(&mut doc, &net);
        // /a.png と a.png は同一絶対 URL＝1 回だけ fetch・ストア 1 エントリ
        assert_eq!(doc.images.len(), 1);
        assert_eq!((doc.images[0].width, doc.images[0].height), (2, 2));
        let fetches = net
            .log
            .borrow()
            .iter()
            .filter(|u| u.ends_with("/a.png"))
            .count();
        assert_eq!(fetches, 1, "URL dedup＝同一 URL は 1 fetch");
        // 成功 2 node が同じ store を共有・broken は Failed（ref 無し）
        assert_eq!(doc.image_refs.len(), 2);
        assert!(doc.image_refs.values().all(|r| r.store == 0));
        // URL 会計は 2 件（a.png=Some・broken=None）
        assert_eq!(doc.loaded_by_url.len(), 2);
        let failed = doc
            .img_load
            .values()
            .filter(|s| **s == ImgLoadState::Failed)
            .count();
        assert_eq!(failed, 1, "broken のみ Failed");
    }

    /// image_manifest は fetch せず候補を絶対 URL で列挙する（roadmap/22 §3）。
    /// data:/src 無し video は除外・相対 src は base で絶対化・Document 非破壊。
    #[test]
    fn image_manifest_enumerates_without_fetch() {
        let html = br#"<body>
            <img src="/a.png">
            <img src="rel/b.png">
            <img src="data:image/png;base64,AAAA">
            <img>
            <video src="v.mp4"></video>
            <video poster="/p.jpg"></video>
            </body>"#;
        let mut e = Engine::new();
        let doc = e.parse_html(html, "https://ex.jp/dir/page");
        let m = e.image_manifest(&doc);
        let urls: Vec<&str> = m.iter().map(|c| c.url.as_str()).collect();
        // 相対 /a.png・rel/b.png（page 相対）・video poster /p.jpg の 3 件。
        // data: img・src 無し img・poster 無し video src は除外。
        assert_eq!(
            urls,
            vec![
                "https://ex.jp/a.png",
                "https://ex.jp/dir/rel/b.png",
                "https://ex.jp/p.jpg",
            ]
        );
        assert!(m.iter().all(|c| c.kind == ResourceKind::Image));
        // 非破壊: 列挙で取得しない
        assert!(doc.images.is_empty());
        assert!(doc.image_refs.is_empty());
        assert!(doc.img_load.is_empty());
        // node は load_image に渡せる（DOM の img/video を指す）
        assert!(m.iter().all(|c| c.node < doc.dom.node_count()));
    }

    #[test]
    fn load_image_reuses_store_for_same_url_no_refetch() {
        // 同一 URL の 2 ノード: 1 つ目で fetch、2 つ目は再 fetch せず store 共有
        let html_body = br#"<body><img src="/a.png"><img src="/a.png"></body>"#;
        let net = BytesNet {
            pages: vec![
                ("https://ex.jp/", html_body.to_vec()),
                ("https://ex.jp/a.png", PNG_2X2.to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let mut doc = e.load("https://ex.jp/", &net).unwrap();
        let idxs: Vec<usize> = {
            let mut v = vec![];
            let mut stack = vec![doc.dom.root()];
            while let Some(id) = stack.pop() {
                if let dom::NodeKind::Element(el) = &doc.dom.node(id).kind {
                    if el.name == "img" {
                        v.push(id.index());
                    }
                }
                for &c in doc.dom.children(id).iter().rev() {
                    stack.push(c);
                }
            }
            v
        };
        assert_eq!(idxs.len(), 2);
        assert!(e.load_image(&mut doc, idxs[0], &net));
        let after_first = net.log.borrow().len();
        assert!(e.load_image(&mut doc, idxs[1], &net));
        assert_eq!(net.log.borrow().len(), after_first, "再 fetch なし（dedup）");
        assert_eq!(doc.images.len(), 1, "store 共有");
        assert_eq!(doc.image_refs.len(), 2, "両ノードに ref");
    }

    #[test]
    fn data_url_img_not_fetched_even_on_load_all() {
        let html_body =
            br#"<body><img src="data:image/png;base64,AAAA"></body>"#;
        let net = BytesNet {
            pages: vec![("https://ex.jp/", html_body.to_vec())],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let mut doc = e.load("https://ex.jp/", &net).unwrap();
        e.load_all_images(&mut doc, &net);
        assert!(doc.images.is_empty());
        // data: は fetch 対象外＝試行も計上しない（img_load 空）
        assert!(doc.img_load.is_empty());
        assert_eq!(net.log.borrow().len(), 1); // 文書本体のみ
    }

    #[test]
    fn parse_html_fetches_no_images() {
        let mut e = Engine::new();
        let doc = e.parse_html(
            br#"<body><img src="https://ex.jp/a.png"></body>"#,
            "about:test",
        );
        assert!(doc.images.is_empty());
        assert!(doc.image_refs.is_empty());
    }

    /// 内部生成ページ（基底パース不能）の `about:` リンクは **verbatim** で `Frame.links` に残る。
    /// shell が prefix で傍受して決定に変えるため（architecture/01 §7）。これが無いと
    /// `about:egress` の同意 5 択・`about:network` の再送リンク等が**リンクごと消える**。
    #[test]
    fn internal_page_about_links_survive_verbatim() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let html = br#"<body><ul>
            <li><a href="about:egress/allow">go</a></li>
            <li><a href="about:egress/cancel">no</a></li>
            <li><a href="javascript:alert(1)">js</a></li>
            <li><a href="">empty</a></li>
            <li><a href="relative/page">rel</a></li>
            </ul></body>"#;
        let doc = e.parse_html(html, "about:egress");
        let frame = e.render(&doc, 320, 1.0);
        let hrefs: Vec<&str> = frame.links.iter().map(|l| l.href.as_str()).collect();
        assert_eq!(
            hrefs,
            ["about:egress/allow", "about:egress/cancel"],
            "about: リンクだけが verbatim で残る（javascript:・空・相対は落ちる）"
        );
    }

    /// 実 Web ページ（基底パース可能）の相対リンクは従来どおり絶対化される（非退行）。
    #[test]
    fn real_page_links_still_absolutized() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let html = br#"<body><ul>
            <li><a href="/abs">a</a></li>
            <li><a href="rel">b</a></li>
            <li><a href="about:egress/allow">c</a></li>
            <li><a href="javascript:void(0)">d</a></li>
            <li><a href="mailto:x@ex.jp">e</a></li>
            </ul></body>"#;
        let doc = e.parse_html(html, "https://ex.jp/dir/page");
        let frame = e.render(&doc, 320, 1.0);
        let hrefs: Vec<&str> = frame.links.iter().map(|l| l.href.as_str()).collect();
        // 実ページの about:（決定リンク）・javascript:・mailto: はリンクにならない。
        // 2026-12-12 以前は urlmin が scheme のある参照を相対パスとして解決し、
        // `https://ex.jp/dir/about:egress/allow` などの 404 へのリンクになっていた
        assert_eq!(hrefs, ["https://ex.jp/abs", "https://ex.jp/dir/rel"]);
    }

    #[test]
    fn image_link_area_collected() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let html_body = br#"<body><p>
            <a href="/next"><img src="/a.png"></a></p></body>"#;
        let net = BytesNet {
            pages: vec![
                ("https://ex.jp/", html_body.to_vec()),
                ("https://ex.jp/a.png", PNG_2X2.to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        assert!(frame
            .links
            .iter()
            .any(|l| l.href == "https://ex.jp/next"));
    }

    #[test]
    fn render_placeholder_then_load_image_resolves_it() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let html_body =
            br#"<body><p><img src="/a.png" width="40" height="30"></p></body>"#;
        let net = BytesNet {
            pages: vec![
                ("https://ex.jp/", html_body.to_vec()),
                ("https://ex.jp/a.png", PNG_2X2.to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let mut doc = e.load("https://ex.jp/", &net).unwrap();
        let img_idx = doc.dom.find_first("img").unwrap().index();

        // 未取得: render は placeholder の hit 領域を 1 つ出す
        let frame = e.render(&doc, 400, 1.0);
        assert_eq!(frame.image_areas.len(), 1);
        assert_eq!(frame.image_areas[0].node, img_idx);
        // 領域は属性寸法（40×30・CSS px=物理 px @scale1）
        assert!((frame.image_areas[0].rect.w - 40.0).abs() < 0.5);
        // 両 shell の当たり判定の唯一の定義（T-05）: 領域の内側は node・外側は None
        let r = &frame.image_areas[0].rect;
        assert_eq!(frame.image_at(r.x + r.w / 2.0, r.y + r.h / 2.0), Some(img_idx));
        assert_eq!(frame.image_at(r.x + r.w + 5.0, r.y + r.h + 5.0), None);

        // scale=2 で hit 領域も 2 倍
        let frame2 = e.render(&doc, 400, 2.0);
        assert!((frame2.image_areas[0].rect.w - 80.0).abs() < 1.0);

        // クリック取得: load_image でストアに載り ref が張られる
        assert!(e.load_image(&mut doc, img_idx, &net));
        assert_eq!(doc.images.len(), 1);
        assert!(doc.image_refs.contains_key(&img_idx));

        // 取得後の render は placeholder 領域を出さない（画像として描く）
        let frame3 = e.render(&doc, 400, 1.0);
        assert!(frame3.image_areas.is_empty());
    }

    #[test]
    fn load_image_failure_recorded_and_not_retried() {
        let html_body = br#"<body><img src="/broken.png"></body>"#;
        let net = BytesNet {
            pages: vec![
                ("https://ex.jp/", html_body.to_vec()),
                ("https://ex.jp/broken.png", b"not an image".to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let mut doc = e.load("https://ex.jp/", &net).unwrap();
        let idx = doc.dom.find_first("img").unwrap().index();
        assert!(!e.load_image(&mut doc, idx, &net));
        assert_eq!(doc.img_load.get(&idx), Some(&ImgLoadState::Failed));
        let fetches_before = net.log.borrow().len();
        // 二度目は再フェッチせず即 false（Failed 記録を尊重）
        assert!(!e.load_image(&mut doc, idx, &net));
        assert_eq!(net.log.borrow().len(), fetches_before, "再フェッチしない");
    }

    #[test]
    fn failed_image_renders_alt_not_placeholder_area() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let html_body =
            br#"<body><p><img src="/broken.png" alt="broken-alt"></p></body>"#;
        let net = BytesNet {
            pages: vec![
                ("https://ex.jp/", html_body.to_vec()),
                ("https://ex.jp/broken.png", b"not an image".to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let mut doc = e.load("https://ex.jp/", &net).unwrap();
        let idx = doc.dom.find_first("img").unwrap().index();
        // 未取得: placeholder の hit 領域あり
        assert_eq!(e.render(&doc, 400, 1.0).image_areas.len(), 1);
        // 取得失敗後: placeholder を出さず alt へ落ちる（hit 領域なし）
        assert!(!e.load_image(&mut doc, idx, &net));
        assert!(e.render(&doc, 400, 1.0).image_areas.is_empty());
    }

    #[test]
    fn video_poster_fetched_lazily_via_load_all() {
        // <video poster> も遅延: load では取得せず、load_all_images で
        // 画像パイプラインを再利用して取得・ref を張る（architecture/01 §9・03 §3.2）
        let html_body = br#"<body><video poster="/p.png" src="m.mp4"></video></body>"#;
        let net = BytesNet {
            pages: vec![
                ("https://ex.jp/", html_body.to_vec()),
                ("https://ex.jp/p.png", PNG_2X2.to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let mut doc = e.load("https://ex.jp/", &net).unwrap();
        assert!(doc.images.is_empty(), "load 時は poster 未取得");
        e.load_all_images(&mut doc, &net);
        assert_eq!(doc.images.len(), 1);
        // video 要素の arena index に poster ref が張られる
        let v_idx = doc.dom.find_first("video").unwrap().index();
        assert!(doc.image_refs.contains_key(&v_idx));
    }

    #[test]
    fn parse_html_does_not_fetch_video_poster() {
        let mut e = Engine::new();
        let doc = e.parse_html(
            br#"<body><video poster="https://ex.jp/p.png" src="m.mp4"></video></body>"#,
            "about:test",
        );
        assert!(doc.images.is_empty());
        assert!(doc.image_refs.is_empty());
    }

    #[test]
    fn render_collects_video_areas() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/dir/",
                "text/html",
                r#"<body>
                   <video width="200" height="100" src="a.mp4"></video>
                   <video width="120" height="60">
                     <source src="b.webm"><source src="c.mp4"></video>
                   </body>"#,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/dir/", &net).unwrap();
        let frame = e.render(&doc, 800, 1.0);
        assert_eq!(frame.videos.len(), 2);
        let srcs: Vec<&str> =
            frame.videos.iter().map(|v| v.src.as_str()).collect();
        // <video src> と 最初の <source src> がそれぞれ絶対化される
        assert!(srcs.contains(&"https://ex.jp/dir/a.mp4"));
        assert!(srcs.contains(&"https://ex.jp/dir/b.webm"));
        // scale=2 で矩形が 2 倍（links と同じ物理 px 契約）
        let frame2 = e.render(&doc, 800, 2.0);
        assert!(
            (frame2.videos[0].rect.w - frame.videos[0].rect.w * 2.0).abs() < 0.5
        );
        assert!(
            (frame2.videos[0].rect.x - frame.videos[0].rect.x * 2.0).abs() < 0.5
        );
    }

    #[test]
    fn render_video_poster_absolute() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = BytesNet {
            pages: vec![
                (
                    "https://ex.jp/",
                    br#"<body><video width="100" height="50" poster="/p.png" src="m.mp4"></video></body>"#.to_vec(),
                ),
                ("https://ex.jp/p.png", PNG_2X2.to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        assert_eq!(frame.videos.len(), 1);
        assert_eq!(frame.videos[0].src, "https://ex.jp/m.mp4");
        assert_eq!(
            frame.videos[0].poster.as_deref(),
            Some("https://ex.jp/p.png")
        );
    }

    #[test]
    fn video_src_attr_wins_over_source_child() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/",
                "text/html",
                r#"<body><video width=100 height=50 src="direct.mp4">
                   <source src="child.webm"></video></body>"#,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        assert_eq!(frame.videos.len(), 1);
        // <video src> が <source> より優先
        assert_eq!(frame.videos[0].src, "https://ex.jp/direct.mp4");
    }

    #[test]
    fn video_data_poster_not_fetched() {
        // <video poster="data:..."> は img と同じ経路で fetch されない
        let net = BytesNet {
            pages: vec![(
                "https://ex.jp/",
                br#"<body><video poster="data:image/png;base64,AAAA" src="m.mp4"></video></body>"#.to_vec(),
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        assert!(doc.images.is_empty());
        assert_eq!(net.log.borrow().len(), 1); // 文書本体のみ
    }

    #[test]
    fn render_video_in_anchor_is_link() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/",
                "text/html",
                r#"<body><a href="/next"><video width="80" height="40" src="m.mp4"></video></a></body>"#,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        // 動画は矩形として videos に、リンクとして links にも出る
        assert_eq!(frame.videos.len(), 1);
        assert!(frame.links.iter().any(|l| l.href == "https://ex.jp/next"));
    }

    /// content_type を返せる SJIS バイト応答ネット（charset 結合テスト用）
    struct CtNet {
        body: Vec<u8>,
        ct: Option<&'static str>,
    }
    impl Net for CtNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            Ok(Response {
                body: self.body.clone(),
                final_url: String::from(url),
                content_type: self.ct.map(String::from),
                post_result: false,
            })
        }
    }

    /// SJIS の <title>/本文が meta 検出で正しく UTF-8 化されて DOM に載る
    #[test]
    fn load_decodes_shift_jis_via_meta() {
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(br#"<html><head><meta charset="shift_jis"><title>"#);
        body.extend_from_slice(&[0x93, 0xFA, 0x96, 0x7B]); // 日本
        body.extend_from_slice(br#"</title></head><body><p>"#);
        body.extend_from_slice(&[0x93, 0xFA, 0x96, 0x7B]); // 日本
        body.extend_from_slice(b"</p></body></html>");
        let net = CtNet { body, ct: None }; // ヘッダ無し→meta で検出
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        assert_eq!(doc.title, "日本");
        let p = doc.dom.find_first("p").unwrap();
        assert_eq!(doc.dom.text_content(p), "日本");
    }

    /// Content-Type ヘッダの charset が meta 無しでも検出に効く
    #[test]
    fn load_decodes_shift_jis_via_content_type() {
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(b"<html><body><p>");
        body.extend_from_slice(&[0x93, 0xFA, 0x96, 0x7B]); // 日本
        body.extend_from_slice(b"</p></body></html>");
        let net = CtNet {
            body,
            ct: Some("text/html; charset=Shift_JIS"),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        let p = doc.dom.find_first("p").unwrap();
        assert_eq!(doc.dom.text_content(p), "日本");
    }

    /// text/plain も charset 検出して <pre> に UTF-8 で流す（二重デコードしない）
    #[test]
    fn load_text_plain_shift_jis_decoded_once() {
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(&[0x93, 0xFA, 0x96, 0x7B]); // 日本
        let net = CtNet {
            body,
            ct: Some("text/plain; charset=shift_jis"),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/t.txt", &net).unwrap();
        let pre = doc.dom.find_first("pre").unwrap();
        assert_eq!(doc.dom.text_content(pre), "日本");
    }

    #[test]
    fn error_page_via_parse_html() {
        let mut e = Engine::new();
        let html_src = format!(
            "<html><head><title>エラー</title></head><body><h1>接続失敗</h1>\
             <p>{}</p></body></html>",
            escape_html("https://例.jp/?a=1&b=2")
        );
        let doc = e.parse_html(html_src.as_bytes(), "about:error");
        assert_eq!(doc.title, "エラー");
        assert!(doc.dom.find_first("h1").is_some());
    }
}
