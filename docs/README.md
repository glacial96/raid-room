# 文書の目次

必要なものだけを読む。1つのことは1か所にだけ書き、ほかからはリンクする。文書は「今の姿」に保つ（経緯は PR とコミットに残る）。

## 何を目指すか（`product/`）

| 文書 | いつ読むか |
|---|---|
| [product/vision.md](product/vision.md) | 何を作るか・作らないかに迷った。判断の基準と目標 |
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
| [specs/rooms.md](specs/rooms.md) | 部屋に入る・作る・移る、左の列、初めの画面を変える |
| [specs/schedule.md](specs/schedule.md) | 日程・出欠を変える、部屋に1つのデータを足す |
| [specs/links.md](specs/links.md) | 軽減・攻撃の時刻を動かす処理、軽減がどの攻撃と一緒に動くかを変える |
| [specs/auto-attacks.md](specs/auto-attacks.md) | オートアタックの区間の、取り込み・見せ方・差し替えを変える |
| [specs/mine.md](specs/mine.md) | 「自分」の選び方・目立たせ方を変える |
| [specs/party-slots.md](specs/party-slots.md) | 枠（ジョブ未定・空き・人数）を変える |
| [specs/hp-check.md](specs/hp-check.md) | HP・バリアの判定を変える |
| [specs/tankbuster-takers.md](specs/tankbuster-takers.md) | T強の判定（だれが受けるか）を変える |
| [specs/usable-skills.md](specs/usable-skills.md) | 攻撃のパネルの「この攻撃に使える軽減」の中身・見せ方を変える |
| [specs/practice-review.md](specs/practice-review.md) | ログとの照合・まとめて照合を変える |
| [specs/live-review.md](specs/live-review.md) | 「振り返り」と「ログから軽減を見る」を変える |
| [specs/web.md](specs/web.md) | Web 版を始める |

## 進め方（`process/`）

| 文書 | いつ読むか |
|---|---|
| [process/cycle.md](process/cycle.md) | 自分で次の開発を選んで進める（定期実行もこれ）。任されている範囲を確かめる |
| [process/cycle-log.md](process/cycle-log.md) | これまでに学んだこと（次から変えること）を見る |
| [process/issues.md](process/issues.md) | まだ直していない不具合・技術課題・未検証のものを、触る場所ごとに見る、足す |

## 手順（`runbooks/`）

| 文書 | いつ読むか |
|---|---|
| [runbooks/verify-ui.md](runbooks/verify-ui.md) | 画面を変えたので、動かして確かめる |
| [runbooks/play-as-user.md](runbooks/play-as-user.md) | 使う人になりきって触り倒し、崩れるところ・戸惑うところを探す |
| [runbooks/review-pr.md](runbooks/review-pr.md) | PR を評価してマージする（ゴール、役の選び方、終わり方） |
| [runbooks/dev-tools.md](runbooks/dev-tools.md) | 実際のログやシートで、計算・取り込み・同期を確かめる（CLI） |
| [runbooks/skills-update.md](runbooks/skills-update.md) | ゲームのパッチでスキルの数値・名前が変わった |
| [runbooks/release.md](runbooks/release.md) | ログイン用のクライアントを用意する、新しい版を出す |
| [runbooks/windows-check.md](runbooks/windows-check.md) | Windows の実機と本物のアカウントで確かめる |

## 使う人向け（`guide/`）

| 文書 | いつ読むか |
|---|---|
| [guide/usage.md](guide/usage.md) | 操作のしかたを知りたい。操作が変わったら直す |
| [guide/privacy.md](guide/privacy.md) | 送る先・保存するもの・権限を変える（使う人への約束なので、同じ PR で直す） |

## 文書を足すとき

- 仕様は機能ごとに1つ。課題ごと・PR ごとの文書は作らない。終わった計画は消し、決めたことだけを仕様か `decisions.md` に移す
- 足したら、この目次に「いつ読むか」を1行で書く（ないと `cargo xtask lint` が止める）
