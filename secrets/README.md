# secrets/

ビルドのときにアプリへ入れる、Google のログイン用のクライアントを置くフォルダ。この README 以外はコミットされません。
用意のしかたは [release.md](../docs/runbooks/release.md)。

- `client_secret_….json`: Google の OAuth クライアント（デスクトップ型。ダウンロードしたまま）

FF Logs のクライアントは入れません（使う人がそれぞれ作ります。`docs/decisions.md`）。
