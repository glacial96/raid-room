#!/usr/bin/env node
// スプレッドシートのタブを、ブラウザで見えるとおりに撮る（docs/runbooks/review-pr.md）。リンクだけで開けるシートに限る。API の回数は使わない。
//   node tools/sheet_shot.js <URL> <タブ名> <出力.png> [幅x高さ]
const { chromium } = require('playwright');

(async () => {
  const [url, tab, out, size = '1600x1000'] = process.argv.slice(2);
  if (!out) {
    console.error('使い方: node tools/sheet_shot.js <URL> <タブ名> <出力.png> [幅x高さ]');
    process.exit(2);
  }
  const [width, height] = size.split('x').map(Number);
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage({ viewport: { width, height }, locale: 'ja-JP' });
    await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 60000 });
    const name = page.locator('.docs-sheet-tab-name').getByText(tab, { exact: true });
    await name.waitFor({ state: 'attached', timeout: 60000 });
    // タブが多いと画面の外にあるので、座標ではなく要素に直接イベントを送る
    await name.evaluate((el) => {
      el.scrollIntoView();
      for (const t of ['mousedown', 'mouseup', 'click']) el.dispatchEvent(new MouseEvent(t, { bubbles: true, view: window }));
    });
    await page.waitForTimeout(5000);
    await page.screenshot({ path: out });
    console.log(out);
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e.message);
  process.exit(1);
});
