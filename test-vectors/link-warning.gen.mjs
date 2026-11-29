// Generates test-vectors/link-warning.json from the DESKTOP sources (external-link-warning @ 67714422e) so the Rust
// port is checked against the real implementation. Run: node --experimental-strip-types gen-lw.mjs <out>
import * as D from './utils/externalLinks/describeLink.ts';
import * as I from './utils/externalLinks/idnDisplay.ts';
import * as R from './utils/externalLinks/registrableDomain.ts';
import * as T from './utils/externalLinks/trustedDomains.ts';
import * as F from './utils/externalLinks/trustedDomainsFilter.ts';
import { secureLocalStore } from './utils/secureLocalStore.ts';
import fs from 'node:fs';

const hosts = ['192.168.1.1', 'a.b.c.example.com', 'alice.github.io', 'x.alice.github.io', 'api.cipherline.chat', 'apple.com', 'bbc.co.uk', 'www.bbc.co.uk',
  'blogspot.com', 'foo.blogspot.com', 'cipherline.chat', 'city.kawasaki.jp', 'foo.kawasaki.jp', 'www.foo.kawasaki.jp', 'co.uk', 'com', 'localhost', 'intranet',
  'evil.localhost', 'example.com.au', 'shop.example.com.au', 'example.co.uk', 'shop.example.co.uk', 'github.io', 'github.com', 'docs.github.com',
  'xn--80ak6aa92e.com', 'www.xn--80ak6aa92e.com', 'xn--abc', 'xn--abc.com', 'xn--mnchen-3ya.de', 'www.xn--mnchen-3ya.de', 'xn--pple-43d.com',
  'xn--e1afmkfd.xn--p1ai', 'xn--80ak6aa92e.xn--p1ai', 'xn--mxail5aa.gr', 'xn--hxajbheg2az3al.xn--qxam', 'xn--wgv71a119e.jp', 'xn--fiqs8s.cn',
  'xn--bcher-kva.example', 'xn--ls8h.la', 'xn--g6w251d.xn--wgbh1c', 'xn--mgbh0fb.xn--kgbechtv', 'xn--9n2bp8q.xn--3e0b707e', 'xn--n3h.com',
  'xn--gogle-0nf.com', 'xn--ggle-0nda.com', 'xn--l8j.com', 'xn--abc-ufo.com', 'xn--a-ecp.ru', 'xn--80aswg.xn--p1ai', '[::1]', 'example.com.', 'a-b.example', 'www.example.com'];
// Encode a few interesting Unicode labels to their ASCII form with the URL parser (as desktop always gets them).
for (const u of ['аpple.com', 'gõogle.com', 'ǃexample.com', 'exa〇mple.com', 'aˈb.com', 'σοφία.gr', 'аррӏе.ru', 'ραγ.com', '日本語.jp', 'テスト.com', '한국.com', 'ab-日本.com', 'ab١٢.com', 'x​ample.com', 'a̸b.com']) {
  try { hosts.push(new URL(`https://${u}/`).hostname); } catch { /* the parser refuses it */ }
}
const uniq = [...new Set(hosts)];
const display = uniq.map((h) => ({ host: h, out: I.hostDisplay(h) }));
const registrable = uniq.map((h) => ({ host: h, out: R.registrableDomain(h) }));

const covers = [];
const entries = ['example.com', 'bbc.co.uk', 'alice.github.io', '192.168.1.1', 'localhost', 'cipherline.chat'];
const targets = ['example.com', 'www.example.com', 'a.b.example.com', 'badexample.com', 'example.com.evil.io', 'www.bbc.co.uk', 'x.alice.github.io', 'github.io',
  '192.168.1.1', '192.168.1.10', 'localhost', 'evil.localhost', 'api.cipherline.chat', 'evilcipherline.chat', 'cipherline.chat.evil.io'];
for (const e of entries) for (const t of targets) covers.push({ entry: e, host: t, out: T.entryCoversHost(e, t) });
const validEntries = ['example.com', 'EXAMPLE.com', 'xn--mnchen-3ya.de', '192.168.1.1', '[::1]', 'localhost', '-bad.com', 'a..b', '.example.com', 'example.com.', 'ex ample.com', '', 'münchen.de', 'a'.repeat(64) + '.com']
  .map((d) => ({ entry: d, out: T.isValidTrustedEntry(d) }));

secureLocalStore.setItem('cipherline_user_id', 'u1');
const setTrusted = (list) => secureLocalStore.setItem('cipherline_trusted_link_domains_u1', JSON.stringify({ v: 1, domains: list }));
const links = [
  ['https://cipherline.chat/', null], ['https://www.cipherline.chat/download', null], ['https://api.cipherline.chat/v1', null], ['https://evilcipherline.chat/', null],
  ['https://cipherline.chat.evil.io/', null], ['https://cipherline.chat@evil.com/', null], ['https://user:pw@shop.www.bbc.co.uk:8443/a/b?q=1#frag', null],
  ['https://www.example.com/a', null], ['https://www.example.co.uk/', null], ['https://alice.github.io/x', null], ['https://github.io/', null],
  ['https://www.münchen.de/', null], ['https://www.xn--mnchen-3ya.de/', null], ['https://аpple.com/login', null], ['https://www.xn--80ak6aa92e.com/a', null],
  ['https://192.168.1.1:8080/admin', null], ['https://localhost/x', null], ['https://co.uk/', null],
  ['https://paypa1.example/login', 'paypal.com'], ['https://paypa1.example/login', 'https://paypal.com'], ['https://paypa1.example/login', 'Pay at paypal.com today'],
  ['https://gist.github.com/x', 'github.com'], ['https://github.com.evil.io/', 'github.com'], ['https://example.com/b', 'www.example.com'],
  ['https://example.com/b', 'click here'], ['https://evil.example/', 'support@paypal.com'], ['https://evil.example/', 'mailto:help@evil.example'],
  ['https://evil.example/', 'аpple.com'], ['https://cipherline.chat/x', 'paypal.com'], ['https://www.example.com/a', 'example.com'],
  ['mailto:support@cipherline.chat', null], ['mailto:help@evil.example', null], ['mailto:billing@аpple.com', null],
  ['mailto:a@example.com,b@example.com?cc=c@example.com&subject=Hi&body=Text', null], ['mailto:a@example.com?cc=b@other.org', null],
  ['mailto:?subject=hello', null], ['mailto:nobody', null], ['mailto:a@example.com', 'paypal.com'], ['mailto:a%40example.com', null],
  ['https://example.com/%E2%80%AE?x=%20y#z', null], ['https://EXAMPLE.com:443/', null], ['https://example.com:8443', null],
];
const describe = [];
for (const trusted of [[], ['example.com', 'xn--mnchen-3ya.de', '192.168.1.1']]) {
  setTrusted(trusted);
  for (const [url, label] of links) describe.push({ url, label, trusted, out: D.describeExternalLink(new URL(url), label ? { label } : {}) });
}
const rows = F.trustedRows(['example.com', 'xn--mnchen-3ya.de', 'bbc.co.uk', 'xn--80ak6aa92e.com', 'github.io.example']);
const filter = ['', ' ', 'EXA', 'münchen', 'mnchen', 'xn--', 'co.uk', 'nothing', 'аррӏе', 'git'].map((q) => ({ query: q, out: F.filterTrustedRows(rows, q).map((r) => r.domain) }));
fs.writeFileSync(process.argv[2], JSON.stringify({ source: 'desktop external-link-warning @ 67714422e', display, registrable, covers, valid_entries: validEntries, describe, filter_rows: rows, filter }, null, 1) + '\n');
console.log('display', display.length, 'registrable', registrable.length, 'covers', covers.length, 'describe', describe.length, 'filter', filter.length);
