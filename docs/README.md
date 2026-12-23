# 文書の目次

必要なものだけを読む。1つのことは1か所にだけ書き、ほかからはリンクする。文書は「今の姿」に保つ（経緯は PR とコミットに残る）。

## 何を目指すか（`product/`）

| 文書 | いつ読むか |
|---|---|
| [product/user-stories.md](product/user-stories.md) | だれの何のために作るか、できること・まだのことを知りたい |
| [product/ui-design.md](product/ui-design.md) | 画面を足す・変える |

## どう作るか

| 文書 | いつ読むか |
|---|---|
| [architecture.md](architecture.md) | どこにコードを置くか迷った、クレートや機能を足す、データの形・保存先を知りたい |
| [decisions.md](decisions.md) | 今の作りの理由を知りたい、別の方法に変えようとしている |

## 機能の仕様（`specs/`）

| 文書 | いつ読むか |
|---|---|
| [specs/sheet-sync.md](specs/sheet-sync.md) | スプレッドシートの正本・同期・合わせ方を変える |
| [specs/sheet-layout.md](specs/sheet-layout.md) | 「軽減表」タブの見た目・列・行を変える |
| [specs/schedule.md](specs/schedule.md) | 部屋・日程・出欠を変える、部屋に1つのデータを足す |
| [specs/party-slots.md](specs/party-slots.md) | 枠（ジョブ未定・空き・人数）を変える |
| [specs/hp-check.md](specs/hp-check.md) | HP・バリアの判定を変える |
| [specs/web.md](specs/web.md) | Web 版を始める |

## 進め方（`process/`）

| 文書 | いつ読むか |
|---|---|
| [process/issues.md](process/issues.md) | 不具合・技術課題・未検証のものを見る、足す |

## 手順（`runbooks/`）

| 文書 | いつ読むか |
|---|---|
| [runbooks/verify-ui.md](runbooks/verify-ui.md) | 画面を変えたので、動かして確かめる |
| [runbooks/skills-update.md](runbooks/skills-update.md) | ゲームのパッチでスキルの数値・名前が変わった |
| [runbooks/release.md](runbooks/release.md) | ログイン用のクライアントを用意する、新しい版を出す |
| [runbooks/windows-check.md](runbooks/windows-check.md) | Windows の実機と本物のアカウントで確かめる |

## 使う人向け（`guide/`）

| 文書 | いつ読むか |
|---|---|
| [guide/usage.md](guide/usage.md) | 操作のしかたを知りたい。操作が変わったら直す |

## 文書を足すとき

- 仕様は機能ごとに1つ。課題ごと・PR ごとの文書は作らない。終わった計画は消し、決めたことだけを仕様か `decisions.md` に移す
- 足したら、この目次に「いつ読むか」を1行で書く（ないと `cargo xtask lint` が止める）
