// Creator Pulse — Trend Radar: search any topic, or follow your watchlist; news flashes, trends and content ideas.
// Uses $, TAURI, openLink from app.js. Everything from the scan goes in as text, never as HTML.
(() => {

let TR = {};          // what's on screen
let WATCH = {};       // my watchlist (default areas)
let trQuery = null;   // null = watchlist, else the topic searched
let trFilter = 'all';
const TR_SEEN = 'cpTrendsSeen';
const TR_STALE_MS = 12 * 3600e3;

async function trLoad() {
  if (TAURI()) { try { return await TAURI().invoke('get_trends'); } catch (_) {} }
  try { const r = await fetch('/api/trends', { cache: 'no-store' }); if (r.ok) return r.json(); } catch (_) {}
  return {};
}
async function trScanCall() {
  if (TAURI()) return TAURI().invoke('trends_scan');
  const r = await fetch('/api/trends/scan', { method: 'POST' });
  const j = await r.json(); if (j.error) throw new Error(j.error); return j;
}
async function trSearchCall(query, cached) {
  if (TAURI()) return TAURI().invoke('trends_search', { query, cached: !!cached });
  const r = await fetch('/api/trends/search', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ query, cached: !!cached }) });
  const j = await r.json(); if (j.error) throw new Error(j.error); return j;
}
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
const seenAt = () => { try { return localStorage.getItem(TR_SEEN) || ''; } catch (_) { return ''; } };
const flashes = () => (TR.analysis && TR.analysis.flashes) || [];
const watchFlashes = () => (WATCH.analysis && WATCH.analysis.flashes) || [];
const fresh = () => watchFlashes().filter(() => WATCH.scanned_at && WATCH.scanned_at > seenAt());

function badge() {
  const b = $('#tr-badge'); const n = fresh().length;
  b.hidden = !n || page === 'trends'; b.textContent = n;
}

function toastFlashes() {
  const list = fresh().filter((f) => (f.importance || 0) >= 4).slice(0, 3);
  if (!list.length) return;
  const t = el('div', 'toast flash-toast'); t.setAttribute('role', 'status');
  const head = el('div', 't-head'); const x = Object.assign(el('button', null, '✕'), { ariaLabel: 'Dismiss' });
  x.onclick = () => t.remove();
  head.append('⚡ News flash', x); t.append(head);
  for (const f of list) {
    const a = el('a', null, f.title); a.href = '#trends';
    a.style.cssText = 'display:block;margin:4px 0;color:inherit;font-weight:600;text-decoration:none';
    t.append(a);
  }
  $('#toasts').append(t); setTimeout(() => t.remove(), 15000);
}

function recentChips() {
  const list = (WATCH.recent_searches || []).map((r) => r.query).filter(Boolean);
  const mk = (label, q) => {
    const b = el('button', null, label); b.type = 'button'; b.setAttribute('aria-pressed', String(q === trQuery));
    b.onclick = () => { if (q === null) showWatch(); else openSearch(q, true); }; return b;
  };
  $('#tr-recent').replaceChildren(mk('★ My watchlist', null), ...list.map((q) => mk(q, q)));
}

function render() {
  recentChips();
  const when = TR.scanned_at ? new Date(TR.scanned_at) : null;
  const what = trQuery ? `“${trQuery}”` : 'My watchlist';
  $('#tr-when').textContent = '· ' + what + (when ? ' · ' + when.toLocaleString('en-IN', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }) + (TR.model ? ' · ' + TR.model : '') : ' · not scanned yet');
  const areas = [...new Set(flashes().map((f) => f.area).filter(Boolean))].slice(0, 8);
  const kinds = [['all', 'All'], ...areas.map((a) => ['area:' + a, a[0].toUpperCase() + a.slice(1)]),
    ['trend', 'Search trends'], ['viral', 'Viral'], ['interest', 'Wikipedia'], ['news', 'News'], ['social', 'Social'], ['web', 'Web + X'], ['research', 'Research'], ['preprint', 'Preprints'], ['trial', 'Trials']];
  $('#tr-filters').replaceChildren(...kinds.map(([k, label]) => {
    const b = el('button', null, label); b.type = 'button'; b.setAttribute('aria-pressed', String(trFilter === k));
    b.onclick = () => { trFilter = k; render(); }; return b;
  }));
  const isNew = (f) => !trQuery && fresh().includes(f);
  let fl = flashes();
  if (!fl.length && TR.items) {
    // no AI summary: show the raw items, taking turns across sources so no one source crowds the rest out
    const by = {}; for (const i of TR.items) (by[i.source] = by[i.source] || []).push(i);
    const queues = Object.values(by); const mixed = [];
    while (mixed.length < 60 && queues.some((q) => q.length)) for (const q of queues) if (q.length) mixed.push(q.shift());
    const x = (i) => i.extra || {};
    fl = mixed.map((i) => ({ title: i.title, kind: i.kind, url: i.url, evidence: i.source,
      summary: [i.date, x(i).traffic && (String(x(i).traffic).includes('posts') ? x(i).traffic : x(i).traffic + ' searches'),
        x(i).likes != null && (x(i).likes + ' likes'), x(i).account && '@' + x(i).account,
        x(i).change_pct != null && Math.round(x(i).views_7d).toLocaleString('en-IN') + ' views this week (' + (x(i).change_pct >= 0 ? '+' : '') + x(i).change_pct.toFixed(0) + '%)', x(i).views && Math.round(x(i).views).toLocaleString('en-IN') + ' views', x(i).channel, x(i).news].filter(Boolean).join(' · ') }));
  }
  fl = fl.filter((f) => trFilter === 'all' || f.kind === trFilter || (trFilter.startsWith('area:') && f.area === trFilter.slice(5)));
  const box = $('#tr-flashes');
  if (!fl.length) {
    box.replaceChildren(el('p', 'muted', TR.scanned_at ? 'Nothing in this category this time.' : trQuery ? 'Searching…' : 'Press ⟳ Refresh for the first watchlist scan (about a minute), or search any topic above.'));
  } else {
    box.replaceChildren(...fl.map((f) => {
      const c = el('article', 'flash' + (isNew(f) ? ' new' : ''));
      const meta = el('div', 'meta');
      for (const m of [...new Set([f.area, f.kind, f.evidence, f.importance ? '★'.repeat(f.importance) : null])]) if (m) {
        const sp = el('span', /animal|cell|preprint|social|news/.test(String(m)) && m === f.evidence ? 'ev-weak' : '', m); meta.append(sp);
      }
      c.append(meta, el('h3', null, f.title));
      if (f.summary) c.append(el('p', null, f.summary));
      if (f.why_it_matters) c.append(el('p', 'idea', 'Why it matters: ' + f.why_it_matters));
      if (f.content_idea) c.append(el('p', 'idea', '💡 ' + f.content_idea));
      if (f.url) { const a = el('a', null, 'Open source →'); a.href = '#'; a.onclick = (e) => { e.preventDefault(); openLink(f.url); }; c.append(a); }
      return c;
    }));
  }
  trendingNow(); statusBar();
  const A = TR.analysis || {};
  const li = (t) => el('li', null, t);
  $('#tr-trends').replaceChildren(...(A.trends || []).map((t) => li(`${t.momentum === 'rising' ? '↑' : t.momentum === 'fading' ? '↓' : '→'} ${t.topic}${t.area ? ' (' + t.area + ')' : ''} — ${t.signal || ''}`)));
  $('#tr-patterns').replaceChildren(...(A.content_patterns || []).map((p) => li(p)));
  $('#tr-ideas').replaceChildren(...(A.ideas || []).map((i) => li(`${i.format ? '[' + i.format + '] ' : ''}${i.hook}`)));
  if (!(A.trends || []).length) $('#tr-trends').append(li(TR.analysis_error ? 'No AI summary: ' + TR.analysis_error : 'Appears after a scan with an AI connected.'));
  $('#tr-sources').replaceChildren(...(TR.sources || []).map((s) => li(`${s.ok ? '✓' : '·'} ${s.name}: ${s.ok ? s.count + ' items' : s.error}`)));
}

function busy(on, label) {
  for (const b of [$('#tr-scan'), $('#tr-search button')]) b.disabled = on;
  $('#tr-scan').textContent = on ? (label || '⟳ Working…') : '⟳ Refresh';
}

function trendingNow() {
  const items = TR.items || [];
  const gt = items.filter((i) => i.kind === 'trend');
  const yt = items.filter((i) => i.kind === 'viral');
  const wk = items.filter((i) => i.kind === 'interest');
  const rise = TR.rising || [];
  $('#tr-now').hidden = !gt.length && !yt.length && !wk.length && !rise.length;
  $('#tr-gt-note').textContent = trQuery ? '· matching your topic' : '· India and US, right now';
  const link = (text, url, extra) => { const a = el('a', null, text); a.href = '#'; a.onclick = (e) => { e.preventDefault(); openLink(url); }; if (extra) a.append(el('b', null, extra)); return a; };
  $('#tr-gt').replaceChildren(...(gt.length ? gt.slice(0, 30).map((i) => link(i.title, i.url, (i.extra || {}).traffic)) : [el('span', 'muted', 'Nothing trending for this topic right now.')]));
  $('#tr-rise-note').textContent = TR.compared_with ? '· vs ' + new Date(TR.compared_with).toLocaleDateString('en-IN', { day: 'numeric', month: 'short' }) : '· first scan, no comparison yet';
  $('#tr-rise').replaceChildren(...(rise.length ? rise.slice(0, 20).map((r) => {
    const tag = r.is_new && TR.compared_with ? ' new' : r.before ? ' ' + (r.count / r.before >= 1 ? '↑' : '↓') + (r.count / r.before).toFixed(1) + '×' : ' ×' + r.count;
    const a = link(r.term, (r.urls || [])[0] || '#', tag); a.title = `${r.count} results mention it now` + (r.before ? `, ${r.before} last scan` : ''); return a;
  }) : [el('span', 'muted', 'Appears after a scan.')]));
  $('#tr-wiki').replaceChildren(...(wk.length ? wk.slice(0, 10).map((i) => {
    const x = i.extra || {}; const li = el('li'); li.append(link(i.title, i.url));
    const ch = x.change_pct || 0;
    li.append(el('span', null, ` · ${Math.round(x.views_7d || 0).toLocaleString('en-IN')} views · ${ch >= 0 ? '▲' : '▼'} ${Math.abs(ch).toFixed(0)}%`));
    return li;
  }) : [el('li', 'muted', 'No matching Wikipedia article.')]));
  $('#tr-yt').replaceChildren(...yt.slice(0, 12).map((i) => {
    const li = el('li'); li.append(link(i.title, i.url));
    const x = i.extra || {}; li.append(el('span', null, ' · ' + [x.channel, x.views && Math.round(x.views).toLocaleString('en-IN') + ' views', x.region].filter(Boolean).join(' · ')));
    return li;
  }));
}

function statusBar() {
  const box = $('#tr-status'); box.replaceChildren();
  const add = (text, btnLabel, onClick) => {
    const w = el('div', 'warn'); w.append(el('span', null, text));
    if (btnLabel) { const b = el('button', 'btn ghost', btnLabel); b.type = 'button'; b.onclick = onClick; w.append(b); }
    box.append(w);
  };
  if (TR.analysis_error && /No AI connected/.test(TR.analysis_error)) add('No AI connected: you get trending searches, viral videos, rising topics and all results, but no written summaries or post ideas.', 'Connect an AI', () => { location.hash = '#settings'; });
  for (const s of TR.sources || []) {
    if (s.ok) continue;
    if (s.fix === 'youtube_login') add('YouTube: sign-in expired, so YouTube search and Trending are off. In Terminal run: ./target/release/igaudit youtube-login', null);
    else if (s.fix === 'connect_perplexity') add('Wider web and X: connect Perplexity to include them.', 'Connect', () => { location.hash = '#settings'; });
    else if (s.fix === 'meta_review') add('Instagram: hashtag search needs Meta to approve "Instagram Public Content Access" for your app. Until then, Instagram trends come through the web search.', null);
  }
}

async function scan(auto) {
  if ($('#tr-scan').disabled) return;
  busy(true, '⟳ Scanning…');
  try { WATCH = await trScanCall(); WATCH.recent_searches = (await trLoad()).recent_searches; if (!trQuery) { TR = WATCH; render(); } badge(); if (auto) toastFlashes(); }
  catch (e) { if (!auto) $('#tr-flashes').replaceChildren(el('p', 'muted', '✗ ' + (e.message || e) + (location.protocol === 'https:' ? ' (scans run in the desktop app or the local server)' : ''))); }
  busy(false);
}

function showWatch() { trQuery = null; trFilter = 'all'; TR = WATCH; $('#tr-q').value = ''; render(); }

/// Show a topic: the saved result first (instant), then a fresh search unless asked only for the saved one.
async function openSearch(q, cachedFirst) {
  q = q.trim(); if (!q) return;
  trQuery = q; trFilter = 'all'; $('#tr-q').value = q;
  TR = {}; render();
  if (cachedFirst) {
    try { const c = await trSearchCall(q, true); if (c && c.scanned_at) { TR = c; render(); return; } } catch (_) {}
  }
  busy(true, '⟳ Searching…');
  $('#tr-flashes').replaceChildren(el('p', 'muted', `Searching research, trials, news, Instagram, YouTube and the web for “${q}”… (about a minute)`));
  try {
    const r = await trSearchCall(q, false);
    if (trQuery === q) { TR = r; }
    WATCH.recent_searches = (await trLoad()).recent_searches;
    render();
  } catch (e) { $('#tr-flashes').replaceChildren(el('p', 'muted', '✗ ' + (e.message || e) + (location.protocol === 'https:' ? ' (search runs in the desktop app or the local server)' : ''))); }
  busy(false);
}

window.trendsShow = () => {
  render();
  try { if (WATCH.scanned_at) localStorage.setItem(TR_SEEN, WATCH.scanned_at); } catch (_) {}
  badge();
  setTimeout(() => $('#tr-q').focus(), 50);
};

window.trendsSetup = async () => {
  $('#tr-scan').onclick = () => (trQuery ? openSearch(trQuery, false) : scan(false));
  $('#tr-search').onsubmit = (e) => { e.preventDefault(); openSearch($('#tr-q').value, false); };
  WATCH = await trLoad(); TR = WATCH; render(); badge(); toastFlashes();
  const local = TAURI() || location.protocol === 'http:';
  const stale = () => !WATCH.scanned_at || Date.now() - new Date(WATCH.scanned_at).getTime() > TR_STALE_MS;
  if (local && stale()) setTimeout(() => scan(true), 20000);   // after Update now has had its turn
  if (local) setInterval(() => { if (stale()) scan(true); }, 30 * 60e3);
};
})();
