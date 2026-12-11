# docs/reference — 第三者の参照素材の目録

> 設計の参考にした**第三者の素材**の目録。素材そのものは repo に置かず、upstream へのリンクと版を書く（2026-12-12・T-13）。手元に写しを置くときは `.gitignore` に足す。素材はプロジェクト本体の MIT License（[`../../LICENSE`](../../LICENSE)）の**対象外**で、各素材のライセンスに従う。
> crate にも Android APK にも取り込まない（ビルドの入力にしない）。設計に使うときは citing doc に ①概要 ②使用した内容 ③リンク を転記する（[`../design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) §2.1 の `design/reference/` と同じ作法）。

| 素材 | 出所 | ライセンス | 参照している doc |
|---|---|---|---|
| uBlock Origin（`dist/version` が 1.72.3.9 の master の写し） | <https://github.com/gorhill/uBlock>。2026-12-12 まで `docs/reference/uBlock-master/` に置いていた写しは、この repo の commit `0eb62c7` 以降・`docs/reference/uBlock-master` を外す commit の手前までの履歴にある（`git show 0eb62c7:docs/reference/uBlock-master/README.md`） | GPL-3.0 | [`architecture/02 §6.4`](../design/architecture/02_hal_contract.md)（フィルタ／ブロックの意匠） |
