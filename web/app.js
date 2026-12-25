// Creator Pulse — multi-platform growth dashboard. Instagram reads /api/reports (local Rust server) or data.json (static hosting).
const $ = (s) => document.querySelector(s);
const fmt = new Intl.NumberFormat('en-IN');
const pct = (v) => (v == null || !isFinite(v) ? '—' : (v * 100).toFixed(1) + '%');
const n = (v) => (v == null ? '—' : fmt.format(v));
const css = (v) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();
const COL = () => ({ navy: css('--navy'), royal: css('--royal'), sky: css('--sky'), muted: css('--muted'), line: css('--line') });
const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];

// ---------- theme (Settings → Appearance) ----------
const DARK_Q = matchMedia('(prefers-color-scheme: dark)');
function themePref() { try { return localStorage.getItem('cpTheme') || 'system'; } catch (_) { return 'system'; } }
function applyTheme() {
  const pref = themePref();
  const dark = pref === 'dark' || (pref === 'system' && DARK_Q.matches);
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  for (const b of document.querySelectorAll('#theme-pick button')) b.setAttribute('aria-pressed', String(b.dataset.theme === pref));
}
applyTheme();
function settingsSetup() {
  const menu = $('#set-menu'), opener = $('#settings-open');
  const close = () => { menu.hidden = true; opener.setAttribute('aria-expanded', 'false'); };
  opener.onclick = (e) => {
    e.stopPropagation();
    const open = menu.hidden;
    if (open && window.mfaBadge) window.mfaBadge();
    menu.hidden = !open; opener.setAttribute('aria-expanded', String(open));
    if (open) menu.querySelector('button').focus();
  };
  document.addEventListener('click', (e) => { if (!menu.hidden && !menu.contains(e.target)) close(); });
  document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !menu.hidden) { close(); opener.focus(); } });
  for (const b of menu.querySelectorAll('button')) b.onclick = () => {
    close();
    if (b.dataset.act === 'signout') { const o = $('#acct-out'); if (o) o.click(); return; }
    location.hash = '#settings';
    setTimeout(() => {
      const t = document.getElementById(b.dataset.go); if (!t) return;
      t.scrollIntoView({ behavior: 'smooth', block: 'center' });
      t.classList.remove('flash'); void t.offsetWidth; t.classList.add('flash');
      if (b.dataset.act === 'mfa') { const x = $('#mfa-btns button'); if (x) x.focus(); }
      if (b.dataset.act === 'passkey') { const x = $('#acct-pk'); if (x) x.focus(); }
    }, 80);
  };
  for (const b of document.querySelectorAll('#theme-pick button')) b.onclick = () => {
    try { localStorage.setItem('cpTheme', b.dataset.theme); } catch (_) {}
    applyTheme(); showPage(page, true);
  };
  DARK_Q.addEventListener('change', () => { if (themePref() === 'system') { applyTheme(); showPage(page, true); } });
}

let DATA = { months: [] };
let RECS = [];
let state = { month: null, handle: 'all' };
const charts = {};

async function load() {
  // Desktop app (Tauri): read reports straight from disk.
  if (window.__TAURI__ && window.__TAURI__.core) {
    try { return await window.__TAURI__.core.invoke('get_reports'); } catch (_) { /* fall through */ }
  }
  for (const url of ['/api/reports', 'data.json']) {
    try {
      const r = await fetch(url, { cache: 'no-store' });
      if (r.ok) return r.json();
    } catch (_) { /* try next */ }
  }
  return { months: [] };
}

// ---------- data helpers ----------
const accountsOf = (m) => (m ? m.accounts.filter((a) => !a.error) : []);
const monthObj = (ym) => DATA.months.find((m) => m.month === ym);
const prevMonth = (ym) => { const i = DATA.months.findIndex((m) => m.month === ym); return i > 0 ? DATA.months[i - 1] : null; };
const single = () => state.handle !== 'all';
const pick = (accts) => (state.handle === 'all' ? accts : accts.filter((a) => a.username === state.handle));
const engRate = (a) => (a.totals.reach ? a.totals.total_interactions / a.totals.reach : null);
const isReel = (p) => p.media_product_type === 'REELS';
const mean = (xs) => (xs.length ? xs.reduce((s, x) => s + x, 0) / xs.length : null);
const reach = (p) => (p.insights && p.insights.reach) || 0;
const THIS_MONTH = (() => { const d = new Date(Date.now() + 330 * 60000); return d.toISOString().slice(0, 7); })();
const label = (ym) => new Date(ym + '-01T00:00:00Z').toLocaleDateString('en-IN', { month: 'long', year: 'numeric', timeZone: 'UTC' }) + (ym === THIS_MONTH ? ' (so far)' : '');

function sum(accts, f) { return accts.reduce((s, a) => s + (f(a) || 0), 0); }

// ---------- render ----------
function controls() {
  const sel = $('#month');
  sel.replaceChildren(...[...DATA.months].reverse().map((m) => new Option(label(m.month), m.month)));
  sel.value = state.month;
  sel.onchange = () => { state.month = sel.value; controls(); render(); };
  // handles of the month on screen (a renamed account shows under its name at the time)
  const handles = [...new Set(accountsOf(monthObj(state.month)).map((a) => a.username))];
  if (state.handle !== 'all' && !handles.includes(state.handle)) state.handle = 'all';
  const seg = $('#handles');
  const btn = (val, text) => {
    const b = document.createElement('button');
    b.textContent = text; b.setAttribute('role', 'tab');
    b.setAttribute('aria-selected', String(state.handle === val));
    b.onclick = () => { state.handle = val; controls(); render(); };
    return b;
  };
  seg.replaceChildren(btn('all', handles.length === 2 ? 'Both' : 'All'), ...handles.map((h) => btn(h, '@' + h)));
}

function delta(cur, prev) {
  if (prev == null || !prev || cur == null) return '';
  const d = (cur - prev) / prev;
  const cls = d >= 0 ? 'up' : 'down';
  return `<span class="delta ${cls}">${d >= 0 ? '▲' : '▼'} ${Math.abs(d * 100).toFixed(0)}% vs last month</span>`;
}

function tiles(accts, prevAccts) {
  const groups = [];
  for (const a of accts) {
    const p = prevAccts.find((x) => x.username === a.username);
    const t = a.totals, pt = p && p.totals;
    const items = [
      ['Followers', n(a.followers_now), delta(a.followers_now, p && p.followers_now)],
      ['Accounts reached', n(t.reach), delta(t.reach, pt && pt.reach)],
      ['Views', n(t.views), delta(t.views, pt && pt.views)],
      ['Interactions', n(t.total_interactions), delta(t.total_interactions, pt && pt.total_interactions)],
      ['Engagement (of reach)', pct(engRate(a)), ''],
      ['Posts · Reels', `${n(a.posts_published)} · ${n(a.reels_published)}`, ''],
    ];
    const group = document.createElement('div');
    group.className = 'tile-group';
    if (!single()) group.append(Object.assign(document.createElement('h3'), { className: 'who', textContent: '@' + a.username }));
    const row = document.createElement('div');
    row.className = 'tiles';
    for (const [lbl, val, d] of items) {
      const el = document.createElement('div');
      el.className = 'tile';
      el.innerHTML = `<div class="lbl"></div><div class="val"></div>${d}`;
      el.querySelector('.lbl').textContent = lbl;
      el.querySelector('.val').textContent = val;
      row.append(el);
    }
    group.append(row);
    groups.push(group);
  }
  $('#tiles').replaceChildren(...groups);
}

function hero(accts) {
  const posts = accts.flatMap((a) => a.posts);
  const r = mean(posts.filter(isReel).map(reach)), f = mean(posts.filter((p) => !isReel(p)).map(reach));
  const totalReach = sum(accts, (a) => a.totals.reach);
  const best = [...posts].sort((x, y) => reach(y) - reach(x))[0];
  const owner = best && accts.find((a) => a.posts.includes(best));
  const p = document.createElement('p');
  p.append('In ', b(label(state.month)), ', you reached ', b(n(totalReach)), ' accounts');
  if (r && f) p.append('. Reels reached ', b((r / f).toFixed(1) + '×'), ' more people than regular posts');
  if (best) {
    if (single()) p.append('. Your top post reached ', b(n(reach(best))), ' people.');
    else p.append('. Top post: ', b('@' + owner.username), ' with ', b(n(reach(best))), ' reach.');
  }
  $('#hero').replaceChildren(p);
  function b(t) { const e = document.createElement('b'); e.textContent = t; return e; }
}

function chart(id, cfg) {
  if (charts[id]) charts[id].destroy();
  const c = COL();
  Chart.defaults.color = c.muted;
  Chart.defaults.borderColor = c.line;
  Chart.defaults.font.family = 'system-ui, -apple-system, Segoe UI, Roboto, sans-serif';
  cfg.options = Object.assign({ responsive: true, maintainAspectRatio: false, plugins: { legend: { position: 'bottom' } } }, cfg.options || {});
  charts[id] = new Chart(document.getElementById(id), cfg);
}

function charts_(accts) {
  const c = COL();
  const posts = accts.flatMap((a) => a.posts.map((p) => ({ ...p, handle: a.username }))).sort((x, y) => x.timestamp.localeCompare(y.timestamp));
  const both = state.handle === 'all';
  chart('c-timeline', {
    type: 'bar',
    data: {
      labels: posts.map((p) => p.timestamp.slice(5, 10) + (both ? ' · ' + p.handle.split('_')[0] : '')),
      datasets: [{ label: 'Reach', data: posts.map(reach), backgroundColor: posts.map((p) => (isReel(p) ? c.navy : c.sky)), borderRadius: 4 }],
    },
    options: { plugins: { legend: { display: false }, tooltip: { callbacks: { afterLabel: (ctx) => (isReel(posts[ctx.dataIndex]) ? 'Reel' : 'Post') + (both ? ' · @' + posts[ctx.dataIndex].handle : '') } } } },
  });

  chart('c-format', {
    type: 'bar',
    data: {
      labels: accts.map((a) => (single() ? 'Average reach per item' : '@' + a.username)),
      datasets: [
        { label: 'Reels', data: accts.map((a) => Math.round(mean(a.posts.filter(isReel).map(reach)) || 0)), backgroundColor: c.navy, borderRadius: 6 },
        { label: 'Posts', data: accts.map((a) => Math.round(mean(a.posts.filter((p) => !isReel(p)).map(reach)) || 0)), backgroundColor: c.sky, borderRadius: 6 },
      ],
    },
  });

  const t = (k) => sum(accts, (a) => a.totals[k]);
  chart('c-mix', {
    type: 'doughnut',
    data: { labels: ['Likes', 'Comments', 'Shares', 'Saves'], datasets: [{ data: [t('likes'), t('comments'), t('shares'), t('saves')], backgroundColor: [c.navy, c.royal, c.sky, '#f0b429'], borderWidth: 0 }] },
    options: { cutout: '62%' },
  });

  const byDay = DAYS.map(() => []);
  for (const p of posts) byDay[(new Date(p.timestamp).getDay() + 6) % 7].push(reach(p));
  chart('c-weekday', {
    type: 'bar',
    data: { labels: DAYS, datasets: [{ label: 'Avg reach', data: byDay.map((xs) => Math.round(mean(xs) || 0)), backgroundColor: c.royal, borderRadius: 6 }] },
    options: { plugins: { legend: { display: false }, tooltip: { callbacks: { afterLabel: (ctx) => byDay[ctx.dataIndex].length + ' posts' } } } },
  });

  const handles = [...new Set(DATA.months.flatMap((m) => pick(accountsOf(m)).map((a) => a.username)))];
  const palette = [c.navy, c.royal, c.sky, '#f0b429'];
  const ds = [];
  handles.forEach((h, i) => {
    const series = (f) => DATA.months.map((m) => { const a = accountsOf(m).find((x) => x.username === h); return a ? f(a) : null; });
    const pre = handles.length > 1 ? '@' + h + ' ' : '';
    ds.push({ label: pre ? pre + 'followers' : 'Followers', data: series((a) => a.followers_now), borderColor: palette[i % 4], backgroundColor: palette[i % 4], yAxisID: 'y', tension: 0 });
    ds.push({ label: pre ? pre + 'reach' : 'Reach', data: series((a) => a.totals.reach), borderColor: palette[i % 4], borderDash: [5, 4], backgroundColor: palette[i % 4], yAxisID: 'y1', tension: 0 });
  });
  $('#trend-note').textContent = DATA.months.length < 2 ? 'Fills in from next month — one point per month.' : 'Followers (solid) and reach (dashed) by month.';
  chart('c-trend', {
    type: 'line',
    data: { labels: DATA.months.map((m) => label(m.month)), datasets: ds },
    options: { scales: { y: { title: { display: true, text: 'Followers' } }, y1: { position: 'right', grid: { drawOnChartArea: false }, title: { display: true, text: 'Reach' } } } },
  });
}

function insights(accts, prevAccts) {
  const li = [];
  for (const a of accts) {
    const reels = a.posts.filter(isReel), feed = a.posts.filter((p) => !isReel(p));
    const r = mean(reels.map(reach)), f = mean(feed.map(reach));
    if (r && f) li.push(`@${a.username}: Reels averaged ${n(Math.round(r))} reach vs ${n(Math.round(f))} for regular posts (${(r / f).toFixed(1)}×).`);
    if (a.followers_now && a.totals.reach / a.followers_now > 5) li.push(`@${a.username}: reach is ${Math.round(a.totals.reach / a.followers_now)}× your follower count — most viewers aren't following yet. End Reels with a follow prompt.`);
    if ((a.totals.saves || 0) <= 2) li.push(`@${a.username}: only ${a.totals.saves || 0} saves — try save-worthy carousels (checklists, how-tos).`);
    if ((a.totals.profile_links_taps || 0) === 0) li.push(`@${a.username}: no link taps — add a clear call-to-action to your bio link.`);
    const fo = a.follows || {};
    if (fo.follower != null) li.push(`@${a.username}: ${fo.follower} new follows, ${fo.non_follower} unfollows (net ${fo.follower - fo.non_follower >= 0 ? '+' : ''}${fo.follower - fo.non_follower}).`);
    const p = prevAccts.find((x) => x.username === a.username);
    if (p && p.followers_now) li.push(`@${a.username}: followers ${a.followers_now >= p.followers_now ? 'up' : 'down'} ${Math.abs(a.followers_now - p.followers_now)} since last month.`);
  }
  const clean = (t) => (single() ? t.replace(/^@[\w.]+: /, '').replace(/^./, (c) => c.toUpperCase()) : t);
  $('#insights').replaceChildren(...li.map((t) => Object.assign(document.createElement('li'), { textContent: clean(t) })));
}

function topPosts(accts) {
  const posts = accts.flatMap((a) => a.posts.map((p) => ({ ...p, handle: a.username }))).sort((x, y) => reach(y) - reach(x)).slice(0, 8);
  $('#posts').replaceChildren(...posts.map((p) => {
    const el = document.createElement('div');
    el.className = 'post';
    const tag = Object.assign(document.createElement('span'), { className: 'tag ' + (isReel(p) ? 'Reel' : 'Post'), textContent: (isReel(p) ? 'Reel' : 'Post') + (single() ? '' : ' · @' + p.handle) });
    const cap = Object.assign(document.createElement('p'), { className: 'cap', textContent: p.caption || '(no caption)' });
    const nums = document.createElement('div');
    nums.className = 'nums';
    for (const [k, v] of [['Reach', reach(p)], ['Views', p.insights.views], ['Shares', p.insights.shares]]) {
      const s = document.createElement('span'); s.append(k + ' ', Object.assign(document.createElement('b'), { textContent: n(v) })); nums.append(s);
    }
    el.append(tag, cap, nums);
    if (/^https:\/\//.test(p.permalink || '')) el.append(Object.assign(document.createElement('a'), { href: p.permalink, target: '_blank', rel: 'noopener', textContent: 'Open on Instagram →' }));
    return el;
  }));
}

function render() {
  if (page !== 'instagram') return;
  const m = monthObj(state.month), pm = prevMonth(state.month);
  const accts = pick(accountsOf(m)), prevAccts = pick(accountsOf(pm));
  hero(accts); tiles(accts, prevAccts); charts_(accts); insights(accts, prevAccts); topPosts(accts); recsView();
  const fetched = accountsOf(m).map((a) => a.fetched_at).filter(Boolean).sort().pop();
  $('#footer').textContent = fetched ? `Data fetched ${new Date(fetched).toLocaleString('en-IN')} from the Instagram Graph API. Follower counts are as of that time.` : '';
}

// ---------- recommendations, Ask, tips ----------
const TAURI = () => window.__TAURI__ && window.__TAURI__.core;

async function loadRecs() {
  if (TAURI()) { try { return (await TAURI().invoke('get_recommendations')).handles || []; } catch (_) {} }
  try { const r = await fetch('/api/recommendations', { cache: 'no-store' }); if (r.ok) return (await r.json()).handles || []; } catch (_) {}
  return DATA.recommendations || [];
}

function recsView() {
  const list = RECS.filter((r) => state.handle === 'all' || r.handle.replace('@', '') === state.handle);
  $('#recs-card').hidden = !list.length;
  if (!list.length) return;
  const g = list.map((r) => r.generated_at).sort().pop();
  $('#recs-meta').textContent = 'From the latest in-depth analysis' + (g ? ' · ' + new Date(g).toLocaleDateString('en-IN') : '');
  const box = $('#recs');
  box.replaceChildren();
  for (const r of list) {
    if (r.summary || r.doc) {
      const head = document.createElement('div');
      head.className = 'rec-head';
      if (!single()) head.append(Object.assign(document.createElement('h3'), { textContent: r.handle }));
      if (r.summary) head.append(Object.assign(document.createElement('p'), { className: 'muted', textContent: r.summary }));
      if (/^https:\/\//.test(r.doc || '')) head.append(Object.assign(document.createElement('a'), { href: r.doc, target: '_blank', rel: 'noopener', textContent: 'Full analysis & 30-day plan →' }));
      box.append(head);
    }
    for (const [cls, title, items] of [['fix', 'Fix now', r.fixes], ['keep', 'Keep doing', r.keep], ['test', 'Test next', r.test]]) {
      if (!items || !items.length) continue;
      const d = document.createElement('div'); d.className = cls;
      d.append(Object.assign(document.createElement('h3'), { textContent: title }));
      const ul = document.createElement('ul');
      for (const it of items.slice(0, 5)) ul.append(Object.assign(document.createElement('li'), { textContent: it }));
      d.append(ul); box.append(d);
    }
  }
}

function allTips() {
  const tips = [];
  for (const r of RECS) {
    if (single() && r.handle.replace('@', '') !== state.handle) continue;
    for (const t of r.tips || []) tips.push({ head: single() ? '' : r.handle, text: t.text, why: t.why });
  }
  // live, data-derived tips so there is something useful even before the first in-depth analysis
  for (const li of document.querySelectorAll('#insights li')) tips.push({ head: 'This month', text: li.textContent });
  return tips;
}

let tipTimer = null, tipIdx = 0;
function tipsOn() { try { return localStorage.getItem('igTips') !== 'off'; } catch (_) { return true; } }
function showTip() {
  const tips = allTips();
  if (!tips.length || !tipsOn()) return;
  const t = tips[tipIdx++ % tips.length];
  const box = $('#toasts');
  while (box.children.length >= 2) box.firstChild.remove();
  const el = document.createElement('div'); el.className = 'toast'; el.setAttribute('role', 'status');
  const head = document.createElement('div'); head.className = 't-head';
  const close = Object.assign(document.createElement('button'), { textContent: '✕', ariaLabel: 'Dismiss tip' });
  close.onclick = () => el.remove();
  head.append('💡 Tip' + (t.head ? ' · ' + t.head : ''), close);
  el.append(head, Object.assign(document.createElement('div'), { textContent: t.text }));
  if (t.why) el.append(Object.assign(document.createElement('div'), { className: 't-why', textContent: 'Why: ' + t.why }));
  box.append(el);
  setTimeout(() => el.remove(), 20000);
}
function tipsSetup() {
  const b = $('#tips-toggle');
  const paint = () => { const on = tipsOn(); b.textContent = on ? 'Tips on' : 'Tips off'; b.setAttribute('aria-pressed', String(on)); };
  b.onclick = () => { try { localStorage.setItem('igTips', tipsOn() ? 'off' : 'on'); } catch (_) {} paint(); if (tipsOn()) showTip(); };
  paint();
  setTimeout(showTip, 4000);
  clearInterval(tipTimer);
  tipTimer = setInterval(showTip, 90000);
}

const SUGGEST = [
  'What should I post this week, with hooks written out?',
  'Which of my hooks work best, and which lose people?',
  'Which hashtags are helping and which are wasted?',
  'Why do so few viewers follow me, and how do I fix it?',
];
function askSetup() {
  const dlg = $('#ask');
  $('#ask-chips').replaceChildren(...SUGGEST.map((q) => { const b = Object.assign(document.createElement('button'), { type: 'button', textContent: q }); b.onclick = () => { $('#ask-q').value = q; }; return b; }));
  $('#ask-open').onclick = () => {
    $('#ask-scope').textContent = (single() ? 'About the selected handle' : 'About both handles') + ' · uses your saved reports, nothing else.';
    aiSelect($('#ask-ai')); dlg.showModal(); $('#ask-q').focus();
  };
  $('#ask-go').onclick = async () => {
    const q = $('#ask-q').value.trim(); if (!q) return;
    const go = $('#ask-go'); go.disabled = true; $('#ask-status').textContent = 'Thinking… (up to a minute)'; $('#ask-a').textContent = '';
    let text;
    try {
      const j = await aiCall('ask', { question: q, handle: state.handle, provider: $('#ask-ai').value });
      text = j.answer + '\n\n— ' + j.model;
    } catch (e) {
      text = 'Couldn\'t get an answer: ' + (e.message || e) + (location.protocol === 'https:' ? '\n(Ask works in the desktop app or the local server, not the hosted website.)' : '');
    }
    $('#ask-a').textContent = text; $('#ask-status').textContent = ''; go.disabled = false;
  };
}

// ---------- Reports menu + Analyse now ----------
const SHEET_URL = 'https://claude.ai/artifact/6aCfqSCRFgWDGwuQsRKdvf';
function openLink(url) {
  if (!/^https:\/\//.test(url)) return;
  if (window.__TAURI__ && window.__TAURI__.opener) window.__TAURI__.opener.openUrl(url);
  else window.open(url, '_blank', 'noopener');
}
// in the desktop app, send every outside link to the browser
document.addEventListener('click', (ev) => {
  const a = ev.target.closest && ev.target.closest('a[href^="https://"]');
  if (a && window.__TAURI__) { ev.preventDefault(); openLink(a.href); }
});

function reportsMenu() {
  const list = $('#reports-list'), btn = $('#reports-btn');
  const item = (title, sub, url) => {
    const a = Object.assign(document.createElement('a'), { href: url, target: '_blank', rel: 'noopener' });
    a.append(title, Object.assign(document.createElement('small'), { textContent: sub }));
    return a;
  };
  const items = RECS.filter((r) => /^https:\/\//.test(r.doc || '')).map((r) => item(r.handle, 'Full analysis & 30-day plan', r.doc));
  items.push(item('Post-by-post & monthly sheet', 'Every post scored · audit checklist', SHEET_URL));
  list.replaceChildren(...items);
  btn.onclick = (e) => { e.stopPropagation(); list.hidden = !list.hidden; btn.setAttribute('aria-expanded', String(!list.hidden)); };
  document.addEventListener('click', () => { list.hidden = true; btn.setAttribute('aria-expanded', 'false'); });
}

function analyseSetup() {
  const dlg = $('#analyse-dlg');
  $('#analyse').onclick = () => { $('#analyse-log').textContent = ''; $('#analyse-status').textContent = ''; dlg.showModal(); };
  $('#analyse-go').onclick = async () => {
    const go = $('#analyse-go'); go.disabled = true; $('#analyse-status').textContent = 'Working… keep this window open';
    let log;
    try {
      if (TAURI()) log = await TAURI().invoke('analyse');
      else { const r = await fetch('/api/analyse', { method: 'POST' }); log = (await r.json()).log; }
    } catch (e) { log = '✗ ' + (e.message || e) + (location.protocol === 'https:' ? '\n(Analyse works in the desktop app or the local server.)' : ''); }
    $('#analyse-log').textContent = log;
    DATA = await load(); DATA.months.sort((a, b) => a.month.localeCompare(b.month));
    RECS = await loadRecs(); reportsMenu(); showPage(page);
    $('#analyse-status').textContent = 'Done — recommendations and tips updated.'; go.disabled = false;
  };
}

async function updateNow(auto) {
  const btn = $('#update'); if (btn.disabled) return;
  btn.disabled = true; const old = btn.textContent; btn.textContent = '↻ Updating…';
  let log = '';
  try {
    if (TAURI()) log = await TAURI().invoke('update_now');
    else { const r = await fetch('/api/update', { method: 'POST' }); log = (await r.json()).log; }
  } catch (e) { log = '✗ ' + (e.message || e); }
  DATA = await load(); DATA.months.sort((a, b) => a.month.localeCompare(b.month));
  YT = await loadYT(); LI = await loadLI(); if (window.threadsLoad) await window.threadsLoad();
  if (DATA.months.length) { state.month = DATA.months[DATA.months.length - 1].month; controls(); }
  ytMonth = null; liMonth = null; showPage(page);
  btn.disabled = false; btn.textContent = old;
  const el = document.createElement('div'); el.className = 'toast'; el.setAttribute('role', 'status');
  const head = document.createElement('div'); head.className = 't-head';
  const close = Object.assign(document.createElement('button'), { textContent: '✕', ariaLabel: 'Dismiss' });
  close.onclick = () => el.remove();
  head.append('↻ Updated ' + new Date().toLocaleTimeString('en-IN', { hour: '2-digit', minute: '2-digit' }), close);
  el.append(head, Object.assign(document.createElement('div'), { textContent: log, style: 'white-space:pre-line' }));
  $('#toasts').append(el); setTimeout(() => el.remove(), auto ? 8000 : 20000);
}
function updateSetup() {
  $('#update').onclick = () => updateNow(false);
  // auto-refresh when this month's data is missing or older than 6 hours (desktop app / local server only)
  const cur = DATA.months.find((m) => m.month === THIS_MONTH);
  const stale = !cur || !cur.as_of || Date.now() - new Date(cur.as_of).getTime() > 6 * 3600e3;
  if (stale && (TAURI() || location.protocol === 'http:')) updateNow(true);
}

// ---------- YouTube ----------
let YT = { configured: false, months: [] };
let ytMonth = null;
async function loadYT() {
  if (TAURI()) { try { return await TAURI().invoke('get_youtube'); } catch (_) {} }
  try { const r = await fetch('/api/youtube', { cache: 'no-store' }); if (r.ok) return r.json(); } catch (_) {}
  return DATA.youtube || { configured: false, months: [] };
}
const hms = (s) => { s = Math.round(+s || 0); const m = Math.floor(s / 60); return m ? `${m}m ${String(s % 60).padStart(2, '0')}s` : `${s}s`; };
const SRC = { YT_SEARCH: 'YouTube search', SUBSCRIBER: 'Subscribers', RELATED_VIDEO: 'Suggested videos', SHORTS: 'Shorts feed', EXT_URL: 'External sites', BROWSE: 'Browse / Home', NO_LINK_OTHER: 'Direct / unknown', PLAYLIST: 'Playlists', YT_CHANNEL: 'Channel page', NOTIFICATION: 'Notifications', YT_OTHER_PAGE: 'Other YouTube', END_SCREEN: 'End screens', HASHTAGS: 'Hashtags', SOUND_PAGE: 'Sound pages' };

function youtube() {
  const has = YT.months.length > 0;
  $('#yt-body').hidden = !has; $('#yt-connect').hidden = has;
  document.querySelector('#page-youtube .controls').hidden = !has;
  if (!has) { $('#yt-channel').textContent = ''; return; }
  const sel = $('#yt-month');
  if (!ytMonth) ytMonth = YT.months[YT.months.length - 1].month;
  sel.replaceChildren(...[...YT.months].reverse().map((m) => new Option(label(m.month), m.month)));
  sel.value = ytMonth; sel.onchange = () => { ytMonth = sel.value; youtube(); };
  const i = YT.months.findIndex((m) => m.month === ytMonth);
  const m = YT.months[i], prev = i > 0 ? YT.months[i - 1] : null;
  const t = m.totals || {}, pt = (prev && prev.totals) || {};
  $('#yt-channel').textContent = '· ' + (m.channel.handle || m.channel.title || '');
  const net = (+t.subscribersGained || 0) - (+t.subscribersLost || 0);
  const vids = m.videos || [];
  const shorts = vids.filter((v) => v.format === 'Short'), longs = vids.filter((v) => v.format === 'Long');
  const best = vids[0];
  const hp = document.createElement('p'); const b = (x) => Object.assign(document.createElement('b'), { textContent: x });
  hp.append('In ', b(label(m.month)), ', your channel got ', b(n(t.views)), ' views and ', b(n(Math.round((t.estimatedMinutesWatched || 0) / 60))), ' hours watched, with ', b((net >= 0 ? '+' : '') + net), ' subscribers.');
  if (best) hp.append(' Top video: ', b(best.title || best.video), ' (', b(n(best.views)), ' views).');
  $('#yt-hero').replaceChildren(hp);
  const imp = m.impressions || {};
  const tiles = [
    ['Subscribers', n(+m.channel.subscribers), ''],
    ['Net subscribers', (net >= 0 ? '+' : '') + net, `${n(t.subscribersGained)} gained · ${n(t.subscribersLost)} lost`],
    ['Views', n(t.views), delta(t.views, pt.views)],
    ['Watch time (hours)', n(Math.round((t.estimatedMinutesWatched || 0) / 60)), delta(t.estimatedMinutesWatched, pt.estimatedMinutesWatched)],
    ['Avg view duration', hms(t.averageViewDuration), ''],
    ['Avg % viewed', t.averageViewPercentage != null ? (+t.averageViewPercentage).toFixed(1) + '%' : '—', ''],
  ];
  if (imp.videoThumbnailImpressions != null) tiles.push(['Thumbnail CTR', (+imp.videoThumbnailImpressionsClickRate).toFixed(1) + '%', n(imp.videoThumbnailImpressions) + ' impressions']);
  tiles.push(['Likes · comments · shares', `${n(t.likes)} · ${n(t.comments)} · ${n(t.shares)}`, '']);
  $('#yt-tiles').replaceChildren(...tiles.map(([l, v, d]) => {
    const el = document.createElement('div'); el.className = 'tile';
    el.innerHTML = '<div class="lbl"></div><div class="val"></div><div class="delta muted"></div>';
    el.querySelector('.lbl').textContent = l; el.querySelector('.val').textContent = v;
    if (d && d.startsWith('<span')) el.querySelector('.delta').outerHTML = d; else el.querySelector('.delta').textContent = d;
    return el;
  }));
  const c = COL();
  const days = m.daily || [];
  chart('yt-daily', { type: 'bar', data: { labels: days.map((d) => d.day.slice(5)), datasets: [
    { type: 'bar', label: 'Views', data: days.map((d) => d.views), backgroundColor: c.royal, borderRadius: 3, yAxisID: 'y' },
    { type: 'line', label: 'Subscribers gained', data: days.map((d) => d.subscribersGained), borderColor: c.navy, backgroundColor: c.navy, tension: 0, yAxisID: 'y1' } ] },
    options: { scales: { y: { title: { display: true, text: 'Views' } }, y1: { position: 'right', grid: { drawOnChartArea: false }, title: { display: true, text: 'Subs gained' } } } } });
  const avg = (xs, k) => (xs.length ? Math.round(xs.reduce((s, v) => s + (+v[k] || 0), 0) / xs.length) : 0);
  chart('yt-format', { type: 'bar', data: { labels: [`Shorts (${shorts.length})`, `Long (${longs.length})`], datasets: [
    { label: 'Avg views', data: [avg(shorts, 'views'), avg(longs, 'views')], backgroundColor: c.navy, borderRadius: 6, yAxisID: 'y' },
    { label: 'Avg % viewed', data: [avg(shorts, 'averageViewPercentage'), avg(longs, 'averageViewPercentage')], backgroundColor: c.sky, borderRadius: 6, yAxisID: 'y1' } ] },
    options: { scales: { y1: { position: 'right', grid: { drawOnChartArea: false }, max: 100 } } } });
  const tr = (m.traffic_sources || []).slice(0, 8);
  chart('yt-traffic', { type: 'bar', data: { labels: tr.map((r) => SRC[r.insightTrafficSourceType] || r.insightTrafficSourceType), datasets: [{ label: 'Views', data: tr.map((r) => r.views), backgroundColor: c.royal, borderRadius: 4 }] },
    options: { indexAxis: 'y', plugins: { legend: { display: false } } } });
  $('#yt-videos').replaceChildren(...vids.slice(0, 8).map((v) => {
    const el = document.createElement('div'); el.className = 'post';
    el.append(Object.assign(document.createElement('span'), { className: 'tag ' + (v.format === 'Short' ? 'Reel' : 'Post'), textContent: v.format === 'Short' ? 'Short' : 'Video' }));
    el.append(Object.assign(document.createElement('p'), { className: 'cap', textContent: v.title || v.video }));
    const nums = document.createElement('div'); nums.className = 'nums';
    for (const [k, val] of [['Views', n(v.views)], ['Avg viewed', (+v.averageViewPercentage || 0).toFixed(0) + '%'], ['Subs', n(v.subscribersGained)]]) {
      const sp = document.createElement('span'); sp.append(k + ' ', Object.assign(document.createElement('b'), { textContent: val })); nums.append(sp);
    }
    el.append(nums);
    if (/^https:\/\//.test(v.url || '')) el.append(Object.assign(document.createElement('a'), { href: v.url, target: '_blank', rel: 'noopener', textContent: 'Open on YouTube →' }));
    return el;
  }));
  $('#yt-footer').textContent = `Data ${m.period.start} to ${m.period.end}, fetched ${new Date(m.fetched_at).toLocaleString('en-IN')} from the YouTube Analytics API.`;
}

let LI = { configured: false, months: [], org_months: [] }, liMonth = null, liAcct = 'member';
async function loadLI() {
  if (TAURI()) { try { return await TAURI().invoke('get_linkedin'); } catch (_) {} }
  try { const r = await fetch('/api/linkedin', { cache: 'no-store' }); if (r.ok) return r.json(); } catch (_) {}
  return DATA.linkedin || { configured: false, months: [], org_months: [] };
}
const liList = () => (liAcct === 'org' ? LI.org_months : LI.months) || [];
const num0 = (x) => (x == null ? null : +x);

function linkedin() {
  const hasOrg = (LI.org_months || []).length > 0;
  $('#li-acct-wrap').hidden = !hasOrg;
  if (!hasOrg) liAcct = 'member';
  const list = liList();
  const has = list.length > 0;
  $('#li-body').hidden = !has; $('#li-connect').hidden = has;
  $('#li-month').parentElement.hidden = !has;
  if (!has) { $('#li-account').textContent = ''; return; }
  const as = $('#li-acct'); as.value = liAcct; as.onchange = () => { liAcct = as.value; liMonth = null; linkedin(); };
  if (!liMonth || !list.some((m) => m.month === liMonth)) liMonth = list[list.length - 1].month;
  const sel = $('#li-month');
  sel.replaceChildren(...[...list].reverse().map((m) => new Option(label(m.month), m.month)));
  sel.value = liMonth; sel.onchange = () => { liMonth = sel.value; linkedin(); };
  const i = list.findIndex((m) => m.month === liMonth);
  const m = list[i], prev = i > 0 ? list[i - 1] : null;
  const t = m.totals || {}, pt = (prev && prev.totals) || {};
  $('#li-account').textContent = '· ' + (m.account.type === 'organization' ? 'Company page' : (m.account.name || 'My profile'));
  const b = (x) => Object.assign(document.createElement('b'), { textContent: x });
  const hp = document.createElement('p');
  hp.append('In ', b(label(m.month)), ', your posts got ', b(n(num0(t.impressions))), ' impressions');
  if (t.members_reached != null) hp.append(' reaching ', b(n(num0(t.members_reached))), ' members');
  hp.append(', with ', b(n(num0(t.engagements))), ' engagements and ', b('+' + n(num0(t.new_followers))), ' followers.');
  const best = (m.top_posts || [])[0];
  if (best) hp.append(' Top post: ', b(n(num0(best.impressions))), ' impressions.');
  $('#li-hero').replaceChildren(hp);
  const tiles = [
    ['Followers', t.followers != null ? n(+t.followers) : '—', ''],
    ['New followers', '+' + n(num0(t.new_followers)), delta(t.new_followers, pt.new_followers)],
    ['Impressions', n(num0(t.impressions)), delta(t.impressions, pt.impressions)],
    ['Members reached', t.members_reached != null ? n(+t.members_reached) : '—', delta(t.members_reached, pt.members_reached)],
    ['Engagements', n(num0(t.engagements)), delta(t.engagements, pt.engagements)],
    ['Engagement rate', t.engagement_rate != null ? (+t.engagement_rate).toFixed(2) + '%' : '—', 'of impressions'],
  ];
  if (t.reactions != null) tiles.push(['Reactions · comments · reposts', `${n(+t.reactions)} · ${n(+t.comments || 0)} · ${n(+t.reshares || 0)}`, '']);
  $('#li-tiles').replaceChildren(...tiles.map(([l, v, d]) => {
    const el = document.createElement('div'); el.className = 'tile';
    el.innerHTML = '<div class="lbl"></div><div class="val"></div><div class="delta muted"></div>';
    el.querySelector('.lbl').textContent = l; el.querySelector('.val').textContent = v;
    if (d && d.startsWith('<span')) el.querySelector('.delta').outerHTML = d; else el.querySelector('.delta').textContent = d;
    return el;
  }));
  const c = COL();
  const days = m.daily || [];
  chart('li-daily', { type: 'bar', data: { labels: days.map((d) => d.date.slice(5)), datasets: [
    { type: 'bar', label: 'Impressions', data: days.map((d) => d.impressions || 0), backgroundColor: c.royal, borderRadius: 3, yAxisID: 'y' },
    { type: 'line', label: 'Engagements', data: days.map((d) => d.engagements || 0), borderColor: c.navy, backgroundColor: c.navy, tension: 0, yAxisID: 'y1' },
    { type: 'line', label: 'New followers', data: days.map((d) => d.new_followers || 0), borderColor: c.sky, backgroundColor: c.sky, tension: 0, yAxisID: 'y1' } ] },
    options: { scales: { y: { title: { display: true, text: 'Impressions' } }, y1: { position: 'right', grid: { drawOnChartArea: false } } } } });
  const WD = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'], acc = WD.map(() => [0, 0]);
  for (const d of days) { const w = (new Date(d.date + 'T00:00:00').getDay() + 6) % 7; acc[w][0] += +d.impressions || 0; acc[w][1]++; }
  chart('li-weekday', { type: 'bar', data: { labels: WD, datasets: [{ label: 'Avg impressions', data: acc.map(([s, k]) => (k ? Math.round(s / k) : 0)), backgroundColor: c.navy, borderRadius: 6 }] },
    options: { plugins: { legend: { display: false } } } });
  const demo = m.demographics || [];
  $('#li-demo-card').hidden = !demo.length;
  $('#li-demo').replaceChildren(...demo.slice(0, 12).map((d) => Object.assign(document.createElement('li'), { textContent: `${d.category}: ${d.value}${d.pct != null ? ' (' + (+d.pct).toFixed(0) + '%)' : ''}` })));
  const posts = m.top_posts || [];
  $('#li-posts-sec').hidden = !posts.length;
  $('#li-posts').replaceChildren(...posts.slice(0, 8).map((p) => {
    const el = document.createElement('div'); el.className = 'post';
    el.append(Object.assign(document.createElement('span'), { className: 'tag ' + (p.type === 'Video' ? 'Reel' : 'Post'), textContent: (p.type ? p.type + ' · ' : '') + (p.published || '') }));
    const nums = document.createElement('div'); nums.className = 'nums';
    const rate = p.impressions ? ((p.engagements || 0) / p.impressions * 100).toFixed(1) + '%' : '—';
    for (const [k, val] of [['Impressions', n(num0(p.impressions))], ['Engagements', n(num0(p.engagements))], ['Rate', rate]]) {
      const sp = document.createElement('span'); sp.append(k + ' ', Object.assign(document.createElement('b'), { textContent: val })); nums.append(sp);
    }
    el.append(nums);
    if (/^https:\/\/(www\.)?linkedin\.com\//.test(p.url || '')) el.append(Object.assign(document.createElement('a'), { href: p.url, target: '_blank', rel: 'noopener', textContent: 'Open on LinkedIn →' }));
    return el;
  }));
  $('#li-footer').textContent = `Data ${m.period.start} to ${m.period.end}, ` + (m.source === 'api' ? 'from the LinkedIn API' : `imported from LinkedIn's export (${m.file || 'xlsx'})`) + `, ${new Date(m.fetched_at).toLocaleString('en-IN')}.`;
}

// ---------- pages ----------
const PAGES = ['overview', 'instagram', 'youtube', 'linkedin', 'threads', 'studio', 'trends', 'settings'];
let page = 'overview';
function showPage(name, keepScroll) {
  page = PAGES.includes(name) ? name : 'overview';
  for (const p of PAGES) document.getElementById('page-' + p).hidden = p !== page;
  for (const a of document.querySelectorAll('.side a')) {
    if (a.dataset.page === page) a.setAttribute('aria-current', 'page'); else a.removeAttribute('aria-current');
  }
  if (page === 'instagram' && DATA.months.length) render();
  if (page === 'overview') overview();
  if (page === 'youtube') youtube();
  if (page === 'linkedin') linkedin();
  if (page === 'threads' && window.threadsShow) window.threadsShow();
  if (page === 'studio' && window.studioShow) window.studioShow();
  if (page === 'trends' && window.trendsShow) window.trendsShow();
  if (page === 'settings') { applyTheme(); if (window.aiCardsShow) window.aiCardsShow(); }
  if (!keepScroll) window.scrollTo(0, 0);
}
window.addEventListener('hashchange', () => showPage(location.hash.slice(1)));

function overview() {
  const m = DATA.months[DATA.months.length - 1];
  const accts = accountsOf(m);
  const hero = $('#ov-hero');
  const p = document.createElement('p');
  const bold = (t) => Object.assign(document.createElement('b'), { textContent: t });
  if (m) {
    p.append('In ', bold(label(m.month)), ', your Instagram reached ', bold(n(sum(accts, (a) => a.totals.reach))),
      ' accounts across ', bold(String(accts.length)), ' handles.');
    const ym = YT.months[YT.months.length - 1];
    if (ym) p.append(' YouTube: ', bold(n(ym.totals && ym.totals.views)), ' views in ', bold(label(ym.month)), '.');
    const lm = LI.months[LI.months.length - 1];
    if (lm) p.append(' LinkedIn: ', bold(n(+lm.totals.impressions || 0)), ' impressions in ', bold(label(lm.month)), '.');
  } else p.append('No data yet. Run Analyse now or the monthly audit to fill this in.');
  hero.replaceChildren(p);

  const card = (title, status, on, rows, href) => {
    const a = Object.assign(document.createElement('a'), { className: 'platform', href });
    const h = document.createElement('h3');
    h.append(title, Object.assign(document.createElement('span'), { className: 'status' + (on ? ' on' : ''), textContent: status }));
    const g = document.createElement('div'); g.className = 'rows';
    for (const [k, v] of rows) g.append(Object.assign(document.createElement('span'), { textContent: k }), Object.assign(document.createElement('b'), { textContent: v }));
    a.append(h, g);
    return a;
  };
  const cards = accts.map((a) => card('Instagram · @' + a.username, 'Connected', true, [
    ['Followers', n(a.followers_now)], ['Accounts reached', n(a.totals.reach)],
    ['Interactions', n(a.totals.total_interactions)], ['Engagement (of reach)', pct(engRate(a))],
  ], '#instagram'));
  const ym = YT.months[YT.months.length - 1];
  if (ym) {
    const t = ym.totals || {};
    cards.push(card('YouTube · ' + (ym.channel.handle || ym.channel.title), 'Connected', true, [
      ['Subscribers', n(+ym.channel.subscribers)], ['Views (month)', n(t.views)],
      ['Watch hours', n(Math.round((t.estimatedMinutesWatched || 0) / 60))], ['Avg % viewed', t.averageViewPercentage != null ? (+t.averageViewPercentage).toFixed(1) + '%' : '—'],
    ], '#youtube'));
  } else cards.push(card('YouTube', 'Not connected', false, [['Subscribers, views, watch time', '—'], ['Retention, CTR, top videos', '—']], '#youtube'));
  const lm = LI.months[LI.months.length - 1];
  if (lm) {
    const t = lm.totals || {};
    cards.push(card('LinkedIn · ' + (lm.account.name || 'My profile'), lm.source === 'api' ? 'Connected' : 'Imported', true, [
      ['Followers', t.followers != null ? n(+t.followers) : '—'], ['Impressions (month)', n(+t.impressions || 0)],
      ['New followers', '+' + n(+t.new_followers || 0)], ['Engagement rate', t.engagement_rate != null ? (+t.engagement_rate).toFixed(2) + '%' : '—'],
    ], '#linkedin'));
  } else cards.push(card('LinkedIn', 'Not connected', false, [['Followers, impressions', '—'], ['Engagement, best days', '—']], '#linkedin'));
  const TH = window.THREADS || { months: [] };
  const latest = {};
  for (const m of TH.months) { const u = m.account.username || ''; if (!latest[u] || m.month > latest[u].month) latest[u] = m; }
  const tms = Object.values(latest);
  if (tms.length) {
    for (const tm of tms) {
    const t = tm.totals || {};
    cards.push(card('Threads · @' + (tm.account.username || ''), 'Connected', true, [
      ['Followers', t.followers != null ? n(+t.followers) : '—'], ['Views (month)', n(+t.views || 0)],
      ['Posts', n(+t.posts || 0)], ['Engagement rate', t.engagement_rate != null ? (+t.engagement_rate).toFixed(2) + '%' : '—'],
    ], '#threads'));
    }
  } else cards.push(card('Threads', 'Not connected', false, [['Followers, views', '—'], ['Likes, replies, reposts', '—']], '#threads'));
  $('#ov-platforms').replaceChildren(...cards);

  const fixes = RECS.flatMap((r) => (r.fixes || []).slice(0, 2).map((f) => `${r.handle}: ${f}`));
  $('#ov-recs-card').hidden = !fixes.length;
  $('#ov-recs').replaceChildren(...fixes.map((t) => Object.assign(document.createElement('li'), { textContent: t })));
}

(async () => {
  DATA = await load();
  DATA.months.sort((a, b) => a.month.localeCompare(b.month));
  RECS = await loadRecs();
  YT = await loadYT();
  LI = await loadLI();
  if (window.threadsLoad) await window.threadsLoad();
  settingsSetup(); if (window.trendsSetup) window.trendsSetup(); askSetup(); tipsSetup(); reportsMenu(); analyseSetup(); updateSetup();
  if (!DATA.months.length) {
    document.querySelector('.ig-body').innerHTML = '<div class="empty">No reports yet. Run <code>./target/release/igaudit monthly</code> first.</div>';
    showPage(location.hash.slice(1) || 'overview');
    return;
  }
  state.month = DATA.months[DATA.months.length - 1].month;
  controls();
  showPage(location.hash.slice(1) || 'overview');
  if ('serviceWorker' in navigator && !window.__TAURI__) navigator.serviceWorker.register('sw.js').catch(() => {});
})();
