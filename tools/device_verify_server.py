#!/usr/bin/env python3
"""実機検証用の HTTP サーバ（implement/37 §8.3・docs/Task.md T-09）。

判定は**サーバ側の受信ログ**で取る（画面だけでは wire が変わったか分からない——DEVELOPMENT §4.1 系の教訓
「判定は受信側のログで取る」）。受信した要求を 1 行ずつ標準出力と `/log` に出す。

使い方（端末とはネットワーク ADB で繋ぐ。`adb reverse` で端末の 127.0.0.1:8099 をこのサーバへ向ける）:

    python3 tools/device_verify_server.py            # 0.0.0.0:8099 で待つ
    ADB=~/Library/Android/sdk/platform-tools/adb
    $ADB connect <端末IP>:5555
    $ADB reverse tcp:8099 tcp:8099
    $ADB shell am start -a android.intent.action.VIEW -d http://127.0.0.1:8099/ jp.legacybrother.shell

経路:
    /            Page One（/second・/two・/redir への link）
    /second      Second Page
    /two         画像 2 枚（/img/a.png・/img/b.png）のページ。既定はプレースホルダ・タップで取得
    /img/<x>.png 1x1 PNG
    /set         Set-Cookie: sid=1（about:cookies の確認用）
    /redir       cross-site の追跡 redirect（127.0.0.1 → localhost・utm 付き）＝ egress 同意 gate が立つ
    /landing     redirect の着地先
    /flip        最初は普通のページ（/second への link）。/arm の後は /redir と同じ cross-site redirect を返す。
                 「BACK で戻った先で gate が立つ」並びを作る（T-09 手順 2: /flip → second → /arm → BACK）
    /arm・/disarm  /flip の切り替え（Mac 側から curl で叩く・受信ログには残る）
    /long        CSS で 20,000px を超える長いページ（段落 400 個＋末尾の緑の箱「END」・先頭に #end へのアンカー）。
                 ビューポート描画（T-12・implement/38）の実機確認用: 末尾までスクロールでき、帯の描き直しで白く
                 ならないこと・`dumpsys meminfo jp.legacybrother.shell` の前後比較
    /slow        5 秒待ってから返すページ（?s=秒 で変えられる）。shell-host で「worker が取得で塞がっている間も
                 今のページをスクロールできる」ことの確認用（T-30・DEVELOPMENT §4.1 の 9）
    /refs?x=1    Referer の確認（同じ origin のリンク・別サイト〔localhost⇔127.0.0.1〕のリンク・画像。architecture/02 §6.6）
    /postform    POST のログインフォーム（/login へ POST。T-28 forms-post）。下に 307 で POST を保つフォーム（/keep）
    POST /login  303 で GET /welcome へ。Cookie を 3 つ置く（lax=属性なし・strict=Strict・nosec=None で Secure
                 無し＝ブラウザは捨てる。RFC 6265bis §5.7）
    /welcome     受け取った Cookie を出す（PRG の着地先）
    POST /keep   307 で POST /echo へ（method と body を保つ・Fetch §4.5）
    POST /echo   受け取った body を表に出す
    /xsite       別サイト（127.0.0.1⇔localhost）から 127.0.0.1 へ POST するフォームとリンクと画像。受信ログの
                 cookie= で SameSite を確かめる（POST と画像には lax が付かず、リンクの GET には付く）
    /form        GET の検索フォーム（文字入力・チェック・選択・送信ボタン 2 つ）。送り先は /search（T-28 forms-get）
    /search      受け取った query をそのまま表に出す（送信の結果の確認用）
    /selfpost    自分自身へ POST するフォーム（POST /selfpost は 200 で結果）。POST の後に戻ると GET のフォームが
                 出る（URL でなく履歴の 1 件ごとに POST の印を持つ・forms-post レビュー M-2）
    /sjisform・/eucform  Shift_JIS・EUC-JP の文書の検索フォーム（GET /search と POST /echo）。送られた query・body が
                 文書の文字コードの percent-encode になっていることを受信ログで見る（T-33）。リンクの query（`本ソ`）も
                 文書の文字コードで（Shift_JIS は `%96{%83\\`＝URL Standard の special-query set の外は素のまま・T-34）
    ⚠️ 受信ログは POST の body（パスワード欄を含む）を平文で残し、0.0.0.0 で待ち受ける。本物の資格情報を入れないこと
    /log         受信ログ（text/plain）。/log?clear=1 で空にする。/log 自身は記録しない
"""

import base64
import datetime
import http.server
import os
import sys
import threading

PORT = int(os.environ.get("PORT", "8099"))

# 1x1 の透明 PNG
PNG_1X1 = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="
)

LOG = []
LOCK = threading.Lock()
FLIP_ARMED = False


def page(title, body):
    return (
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>%s</title></head>"
        "<body><h1>%s</h1>%s</body></html>" % (title, title, body)
    ).encode("utf-8")


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):  # 既定の stderr 出力は使わない（下で 1 行に整形する）
        pass

    def record(self, body=None):
        line = "%s %s %s cookie=%s referer=%s origin=%s" % (
            datetime.datetime.now().strftime("%H:%M:%S"),
            self.command,
            self.path,
            self.headers.get("Cookie", "-"),
            self.headers.get("Referer", "-"),
            self.headers.get("Origin", "-"),
        )
        if body is not None:
            line += " type=%s body=%s" % (self.headers.get("Content-Type", "-"), body.decode("utf-8", "replace"))
        with LOCK:
            LOG.append(line)
        print(line, flush=True)

    def send(self, status, body, ctype="text/html; charset=utf-8", extra=()):
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        for k, v in extra:
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/log":
            with LOCK:
                if "clear=1" in self.path:
                    LOG.clear()
                body = ("\n".join(LOG) + "\n").encode("utf-8")
            return self.send(200, body, "text/plain; charset=utf-8")
        self.record()
        if path == "/":
            return self.send(200, page("Page One", '<p><a href="/second">second</a></p>'
                                                   '<p><a href="/two">two images</a></p>'
                                                   '<p><a href="/redir">tracking redirect</a></p>'))
        if path == "/long":
            paras = "".join("<p>段落 %d — 長いページの確認用の文です。</p>" % i for i in range(1, 401))
            return self.send(200, page("Long Page", '<p><a href="#end">末尾へ</a></p>' + paras
                                       + '<div id="end" style="background-color:#00cc00;padding:20px">END</div>'))
        if path == "/slow":
            secs = 5.0
            for kv in self.path.partition("?")[2].split("&"):
                if kv.startswith("s="):
                    try:
                        secs = min(float(kv[2:]), 60.0)
                    except ValueError:
                        pass
            import time
            time.sleep(secs)
            return self.send(200, page("Slow Page", "<p>slow page (%.1fs)</p>" % secs))
        if path == "/refs":
            other = "localhost" if self.headers.get("Host", "").startswith("127.") else "127.0.0.1"
            return self.send(200, page("Refs", '<p><a href="/second">same origin</a></p>'
                                       '<p><a href="http://%s:8099/second">other site</a></p>'
                                       '<p><img src="/img/a.png" alt="a"></p>' % other))
        if path == "/postform":
            return self.send(200, page("Login", '<form action="/login" method="post">'
                                       '<p><input name="u" size="12"> <input type="password" name="pw" size="12"> '
                                       '<input type="submit" value="ログイン"></p></form>'
                                       '<form action="/keep?k=1" method="post"><p><input type="hidden" name="h" '
                                       'value="あ b&c"><input type="submit" value="307 で送る"></p></form>'))
        if path in ("/sjisform", "/eucform"):
            codec, label = ("shift_jis", "Shift_JIS") if path == "/sjisform" else ("euc_jp", "EUC-JP")
            body = ("<!DOCTYPE html><html><head><title>%s フォーム</title></head><body><h1>%s の文書</h1>"
                    '<form action="/search"><p>検索: <input name="q" size="20"> <input type="submit" value="検索"></p></form>'
                    '<form action="/echo" method="post"><p>送信: <input name="m" size="20"> '
                    '<input type="hidden" name="_charset_"><input type="submit" value="POST"></p></form>'
                    '<p><a href="/search?q=本ソ&amp;w=日本">リンクの query（本ソ・日本）</a></p>'
                    "</body></html>" % (label, label)).encode(codec)
            return self.send(200, body, "text/html; charset=%s" % label)
        if path == "/selfpost":
            return self.send(200, page("Self Post", '<form method="post" action="">'
                                       '<p><input name="u" size="12"> <input type="submit" value="送る"></p></form>'))
        if path == "/welcome":
            import html
            return self.send(200, page("Welcome", "<p>cookie: %s</p>"
                                       % html.escape(self.headers.get("Cookie", "-"))))
        if path == "/xsite":
            return self.send(200, page("Cross Site", '<form action="http://127.0.0.1:%d/echo" method="post">'
                                       '<p><input type="hidden" name="x" value="1"><input type="submit" '
                                       'value="別サイトへ POST"></p></form>'
                                       '<p><a href="http://127.0.0.1:%d/welcome">別サイトへのリンク</a></p>'
                                       '<p><img src="http://127.0.0.1:%d/img/x.png" alt="x"></p>'
                                       % (PORT, PORT, PORT)))
        if path == "/form":
            return self.send(200, page("Form", '<form action="/search">'
                                       '<p>検索: <input name="q" size="24" placeholder="ことばを入れる"> '
                                       '<input type="submit" value="検索"></p>'
                                       '<p><input type="checkbox" name="exact"> 完全一致 '
                                       '<select name="lang"><option value="ja">日本語</option>'
                                       '<option value="en">English</option></select> '
                                       '<input type="hidden" name="src" value="form"> '
                                       '<button name="btn" value="2">別のボタン</button></p></form>'))
        if path == "/search":
            import html
            import urllib.parse
            raw = self.path.partition("?")[2]
            rows = "".join("<li>%s = %s</li>" % (html.escape(k), html.escape(v))
                           for k, v in urllib.parse.parse_qsl(raw, keep_blank_values=True))
            return self.send(200, page("Search", "<p>query: %s</p><ul>%s</ul>" % (html.escape(raw), rows)))
        if path == "/second":
            return self.send(200, page("Second Page", '<p><a href="/">back to one</a></p>'))
        if path == "/two":
            return self.send(200, page("Two Images", '<p><img src="/img/a.png" width="40" height="30"></p>'
                                                     '<p><img src="/img/b.png" width="40" height="30"></p>'))
        if path.startswith("/img/") and path.endswith(".png"):
            return self.send(200, PNG_1X1, "image/png")
        if path == "/set":
            return self.send(200, page("Cookie Set", "<p>sid=1</p>"), extra=[("Set-Cookie", "sid=1; Path=/")])
        if path == "/redir":
            loc = "http://localhost:%d/landing?utm_source=verify&keep=1" % PORT
            return self.send(302, b"", extra=[("Location", loc)])
        if path in ("/arm", "/disarm"):
            global FLIP_ARMED
            FLIP_ARMED = path == "/arm"
            return self.send(200, ("armed=%s\n" % FLIP_ARMED).encode("utf-8"), "text/plain; charset=utf-8")
        if path == "/flip":
            if FLIP_ARMED:
                loc = "http://localhost:%d/landing?utm_source=verify&keep=1" % PORT
                return self.send(302, b"", extra=[("Location", loc)])
            return self.send(200, page("Flip", '<p><a href="/second">second</a></p>'))
        if path == "/landing":
            return self.send(200, page("Landing", "<p>landed</p>"))
        return self.send(404, page("Not Found", ""))

    def do_POST(self):
        path = self.path.split("?", 1)[0]
        n = int(self.headers.get("Content-Length", "0") or "0")
        body = self.rfile.read(n) if n > 0 else b""
        self.record(body)
        if path == "/login":
            return self.send(303, b"", extra=[("Location", "/welcome"),
                                              ("Set-Cookie", "lax=1; Path=/"),
                                              ("Set-Cookie", "strict=1; Path=/; SameSite=Strict"),
                                              ("Set-Cookie", "nosec=1; Path=/; SameSite=None")])
        if path == "/selfpost":
            return self.send(200, page("Self Posted", "<p>posted</p>"))
        if path == "/keep":
            return self.send(307, b"", extra=[("Location", "/echo")])
        if path == "/echo":
            import html
            return self.send(200, page("Echo", "<p>body: %s</p><p>cookie: %s</p>"
                                       % (html.escape(body.decode("utf-8", "replace")),
                                          html.escape(self.headers.get("Cookie", "-")))))
        return self.send(404, page("Not Found", ""))


def main():
    srv = http.server.ThreadingHTTPServer(("0.0.0.0", PORT), Handler)
    print("listening on 0.0.0.0:%d" % PORT, file=sys.stderr, flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()
