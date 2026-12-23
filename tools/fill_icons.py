"""skills.toml の各スキルに icon（ゲーム内アイコンID）を XIVAPI から補完する開発用スクリプト。

使い方: python3 tools/fill_icons.py crates/raid-room-core/data/skills/<パッチ>.toml
既に icon があるスキルは触らない。名前（日本語）で検索し、PvE のプレイヤーアクションを採用する。
"""
import json, re, sys, tomllib, urllib.parse, urllib.request

path = sys.argv[1]
src = open(path, encoding="utf-8").read()
skills = tomllib.loads(src)["skill"]

def lookup(name):
    q = urllib.parse.quote(f'Name="{name}"')
    url = f"https://v2.xivapi.com/api/search?sheets=Action&query={q}&language=ja&fields=Name,Icon,IsPlayerAction,IsPvP,ClassJobLevel"
    req = urllib.request.Request(url, headers={"User-Agent": "raid-room-dev"})
    res = json.load(urllib.request.urlopen(req, timeout=20))["results"]
    # 405 / 784 は仮置きの汎用アイコン
    ok = lambda r: r["fields"]["Icon"]["id"] not in (0, 405, 784) and not r["fields"].get("IsPvP")
    cands = [r for r in res if ok(r) and r["fields"].get("IsPlayerAction") and r["fields"].get("ClassJobLevel", 0) > 0]
    if not cands:
        cands = [r for r in res if ok(r) and r["fields"].get("IsPlayerAction")]
    if not cands:
        cands = [r for r in res if ok(r)]
    if not cands:
        return None
    # 同名が複数あれば最新（row_id が大きい）を採用
    return max(cands, key=lambda r: r["row_id"])["fields"]["Icon"]["id"]

missing = []
for s in skills:
    if "icon" in s:
        continue
    icon = lookup(s["name"])
    if icon is None:
        missing.append(s["name"]); continue
    # id 行の直後に icon を挿入
    pat = re.compile(r'(\nid = "%s"\n)' % re.escape(s["id"]))
    src, n = pat.subn(r'\1icon = %d\n' % icon, src, count=1)
    assert n == 1, s["id"]
    print(f'{s["name"]}: {icon}')
open(path, "w", encoding="utf-8").write(src)
if missing:
    print("見つからなかった:", missing)
