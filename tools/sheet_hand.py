"""ブラウザでスプレッドシートを触る人の操作を、API でまねる開発用スクリプト（docs/runbooks/play-as-user.md）。

使い方: python3 tools/sheet_hand.py <スプレッドシートURL> <操作> ...   行の番号は画面と同じ（1から）、列は A, B…
  tabs                         見えているタブの一覧
  show <タブ> [範囲]            表示されている文字（既定は A1:Z60）と、セルのメモ
  type <タブ> <セル> <値>...    セルを選んで右へ順に入力（チェックは TRUE / FALSE、空文字で消す）
  insert <タブ> <行> [数]       その行の上に空の行を挿入
  copyrow <タブ> <行> <先>      行を丸ごとコピーし、<先> の行の上に「コピーしたセルを挿入」
  pasterow <タブ> <行> <先>     行を丸ごとコピーし、<先> の行に上書きで貼り付け
  moverow <タブ> <行> <先>      行をつかんで、<先> の行の上へ動かす
  delrow <タブ> <行> [数]       行を削除
  inscol / delcol <タブ> <列>   その列の左に列を挿入 / 列を削除
  sort <タブ> <範囲> <列> [desc]  範囲をその列で並べ替え
  （隠れた列は人には選べない。範囲は見えている列だけにするか、全部の列にする）
  color <タブ> <範囲> <RRGGBB>  塗りつぶし
  note <タブ> <セル> <文>       セルにメモを付ける
  duptab <タブ>                タブを複製
認証は環境変数 GOOGLE_SA_KEY_B64（サービスアカウント）。ログイン・保護の警告・元に戻すは、まねできない。
"""
import base64, json, os, re, subprocess, sys, tempfile, time, urllib.parse, urllib.request

b64 = lambda b: base64.urlsafe_b64encode(b).rstrip(b"=")


def token():
    key = json.loads(base64.b64decode(os.environ["GOOGLE_SA_KEY_B64"]))
    now = int(time.time())
    claims = {"iss": key["client_email"], "scope": "https://www.googleapis.com/auth/spreadsheets",
              "aud": key["token_uri"], "iat": now, "exp": now + 3600}
    msg = b64(b'{"alg":"RS256","typ":"JWT"}') + b"." + b64(json.dumps(claims).encode())
    with tempfile.NamedTemporaryFile() as f:  # 所有者だけが読める一時ファイル。終わると消える
        f.write(key["private_key"].encode())
        f.flush()
        sig = subprocess.run(["openssl", "dgst", "-sha256", "-sign", f.name], input=msg, capture_output=True, check=True).stdout
    body = urllib.parse.urlencode({"grant_type": "urn:ietf:params:oauth:grant-type:jwt-bearer", "assertion": (msg + b"." + b64(sig)).decode()})
    return json.load(urllib.request.urlopen(key["token_uri"], body.encode()))["access_token"]


def col(s):
    n = 0
    for c in s.upper():
        n = n * 26 + ord(c) - 64
    return n - 1


def grid(sheet, a1):
    """A1 形式の範囲を GridRange にする（A1、A1:C5、A:C、3:5）"""
    a, _, b = a1.partition(":")
    parse = lambda s: re.fullmatch(r"([A-Za-z]*)(\d*)", s).groups()
    (c1, r1), (c2, r2) = parse(a), parse(b or a)
    g = {"sheetId": sheet}
    if c1:
        g |= {"startColumnIndex": col(c1), "endColumnIndex": col(c2) + 1}
    if r1:
        g |= {"startRowIndex": int(r1) - 1, "endRowIndex": int(r2) if r2 else None}
    return {k: v for k, v in g.items() if v is not None}


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    url, op, args = sys.argv[1], sys.argv[2], sys.argv[3:]
    sid = m.group(1) if (m := re.search(r"/d/([\w-]+)", url)) else url
    auth = {"Authorization": "Bearer " + token(), "Content-Type": "application/json"}

    def call(path, body=None, method=None):
        req = urllib.request.Request(f"https://sheets.googleapis.com/v4/spreadsheets/{sid}{path}",
                                     json.dumps(body).encode() if body is not None else None, auth, method=method)
        try:
            return json.load(urllib.request.urlopen(req))
        except urllib.error.HTTPError as e:
            sys.exit(f"エラー {e.code}: {e.read().decode()[:500]}")

    props = [s["properties"] for s in call("?fields=sheets.properties(sheetId,title,hidden,gridProperties)")["sheets"]]
    visible = {p["title"]: p for p in props if not p.get("hidden")}
    if op == "tabs":
        return print("\n".join(visible))
    if not args or args[0] not in visible:
        sys.exit(f"見えているタブ: {'、'.join(visible)}")
    tab, rest = args[0], args[1:]
    sheet, cols = visible[tab]["sheetId"], visible[tab]["gridProperties"]["columnCount"]
    quoted = "'" + tab.replace("'", "''") + "'"
    rows = lambda i, n=1: {"sheetId": sheet, "dimension": "ROWS", "startIndex": i, "endIndex": i + n}
    whole = lambda i: {"sheetId": sheet, "startRowIndex": i, "endRowIndex": i + 1, "startColumnIndex": 0, "endColumnIndex": cols}
    insert = lambda i, n=1: {"insertDimension": {"range": rows(i, n), "inheritFromBefore": i > 0}}
    copy = lambda a, b: {"copyPaste": {"source": whole(a), "destination": whole(b), "pasteType": "PASTE_NORMAL"}}

    if op == "show":
        rng = urllib.parse.quote(f"{quoted}!{rest[0] if rest else 'A1:Z60'}", safe="")
        fields = "sheets(data(startRow,startColumn,columnMetadata.hiddenByUser,rowMetadata.hiddenByUser,rowData.values(formattedValue,note)))"
        d = call(f"?ranges={rng}&fields={fields}")["sheets"][0]["data"][0]
        name = lambda i: (name(i // 26 - 1) if i >= 26 else "") + chr(65 + i % 26)
        hidden = lambda meta, i: i < len(meta) and meta[i].get("hiddenByUser")
        for i, r in enumerate(d.get("rowData", [])):
            if hidden(d.get("rowMetadata", []), i):
                continue
            out = []
            for j, c in enumerate(r.get("values", [])):
                v, n = c.get("formattedValue", ""), c.get("note", "")
                if (v and v != "FALSE" or n) and not hidden(d.get("columnMetadata", []), j):
                    out.append(f"{name(j + d.get('startColumn', 0))}={v}" + (f"〔メモ: {n}〕" if n else ""))
            if out:
                print(f"{i + d.get('startRow', 0) + 1}: " + " | ".join(out).replace("\n", "⏎"))
        return
    if op == "type":
        rng = urllib.parse.quote(f"{quoted}!{rest[0]}", safe="")
        call(f"/values/{rng}?valueInputOption=USER_ENTERED", {"values": [rest[1:]]}, "PUT")
        return print("入力しました")

    n = lambda k, d=None: int(rest[k]) if len(rest) > k else d
    if op == "insert":
        reqs = [insert(n(0) - 1, n(1, 1))]
    elif op == "copyrow":
        src, dst = n(0) - 1, n(1) - 1
        reqs = [insert(dst), copy(src + (src >= dst), dst)]
    elif op == "pasterow":
        reqs = [copy(n(0) - 1, n(1) - 1)]
    elif op == "moverow":
        reqs = [{"moveDimension": {"source": rows(n(0) - 1), "destinationIndex": n(1) - 1}}]
    elif op == "delrow":
        reqs = [{"deleteDimension": {"range": rows(n(0) - 1, n(1, 1))}}]
    elif op in ("inscol", "delcol"):
        c = {"sheetId": sheet, "dimension": "COLUMNS", "startIndex": col(rest[0]), "endIndex": col(rest[0]) + 1}
        reqs = [{"insertDimension": {"range": c, "inheritFromBefore": c["startIndex"] > 0}} if op == "inscol" else {"deleteDimension": {"range": c}}]
    elif op == "sort":
        order = "DESCENDING" if rest[2:] == ["desc"] else "ASCENDING"
        reqs = [{"sortRange": {"range": grid(sheet, rest[0]), "sortSpecs": [{"dimensionIndex": col(rest[1]), "sortOrder": order}]}}]
    elif op == "color":
        rgb = dict(zip(("red", "green", "blue"), (v / 255 for v in bytes.fromhex(rest[1]))))
        reqs = [{"repeatCell": {"range": grid(sheet, rest[0]), "cell": {"userEnteredFormat": {"backgroundColor": rgb}}, "fields": "userEnteredFormat.backgroundColor"}}]
    elif op == "note":
        reqs = [{"repeatCell": {"range": grid(sheet, rest[0]), "cell": {"note": rest[1]}, "fields": "note"}}]
    elif op == "duptab":
        reqs = [{"duplicateSheet": {"sourceSheetId": sheet, "newSheetName": f"{tab} のコピー"}}]
    else:
        sys.exit(__doc__)
    call(":batchUpdate", {"requests": reqs})
    print("操作しました")


if __name__ == "__main__":
    main()
