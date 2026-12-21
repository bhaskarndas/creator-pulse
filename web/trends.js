// Creator Pulse — Trend Radar: news flashes, rising trends and content ideas from the scan agent.
// Uses $, TAURI, openLink from app.js. Everything from the scan goes in as text, never as HTML.

let TR = {};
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
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
const seenAt = () => { try { return localStorage.getItem(TR_SEEN) || ''; } catch (_) { return ''; } };
const flashes = () => (TR.analysis && TR.analysis.flashes) || [];
const fresh = () => flashes().filter(() => TR.scanned_at && TR.scanned_at > seenAt());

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

function render() {
  const when = TR.scanned_at ? new Date(TR.scanned_at) : null;
  $('#tr-when').textContent = when ? '· scanned ' + when.toLocaleString('en-IN', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }) + (TR.model ? ' · ' + TR.model : '') : '· not scanned yet';
  const kinds = [['all', 'All'], ['area:longevity', 'Longevity'], ['area:fitness', 'Fitness'], ['area:nutrition', 'Nutrition'], ['area:ayurveda', 'Ayurveda'], ['area:yoga', 'Yoga'], ['area:healthy homes', 'Healthy homes'],
    ['research', 'Research'], ['preprint', 'Preprints'], ['trial', 'Trials'], ['news', 'News'], ['social', 'Social'], ['web', 'Web']];
  $('#tr-filters').replaceChildren(...kinds.map(([k, label]) => {
    const b = el('button', null, label); b.type = 'button'; b.setAttribute('aria-pressed', String(trFilter === k));
    b.onclick = () => { trFilter = k; render(); }; return b;
  }));
  const isNew = (f) => fresh().includes(f);
  let fl = flashes();
  if (!fl.length && TR.items) {
    // no AI summary: show the raw items as flashes so the radar still works
    fl = TR.items.slice(0, 30).map((i) => ({ title: i.title, kind: i.kind, url: i.url, summary: i.source + (i.date ? ' · ' + i.date : ''), evidence: i.kind }));
  }
  fl = fl.filter((f) => trFilter === 'all' || f.kind === trFilter || (trFilter.startsWith('area:') && f.area === trFilter.slice(5)));
  const box = $('#tr-flashes');
  if (!fl.length) {
    box.replaceChildren(el('p', 'muted', TR.scanned_at ? 'Nothing in this category this scan.' : 'Press ⚡ Scan now for the first scan (about a minute).'));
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
  const A = TR.analysis || {};
  const li = (t) => el('li', null, t);
  $('#tr-trends').replaceChildren(...(A.trends || []).map((t) => li(`${t.momentum === 'rising' ? '↑' : t.momentum === 'fading' ? '↓' : '→'} ${t.topic}${t.area ? ' (' + t.area + ')' : ''} — ${t.signal || ''}`)));
  $('#tr-patterns').replaceChildren(...(A.content_patterns || []).map((p) => li(p)));
  $('#tr-ideas').replaceChildren(...(A.ideas || []).map((i) => li(`${i.format ? '[' + i.format + '] ' : ''}${i.hook}`)));
  if (!(A.trends || []).length) $('#tr-trends').append(li(TR.analysis_error ? 'No AI summary: ' + TR.analysis_error : 'Appears after a scan with an AI connected.'));
  $('#tr-sources').replaceChildren(...(TR.sources || []).map((s) => li(`${s.ok ? '✓' : '·'} ${s.name}: ${s.ok ? s.count + ' items' : s.error}`)));
}

async function scan(auto) {
  const b = $('#tr-scan'); if (b.disabled) return;
  b.disabled = true; const old = b.textContent; b.textContent = '⚡ Scanning…';
  try { TR = await trScanCall(); render(); badge(); if (auto) toastFlashes(); }
  catch (e) { if (!auto) $('#tr-flashes').replaceChildren(el('p', 'muted', '✗ ' + (e.message || e) + (location.protocol === 'https:' ? ' (scans run in the desktop app or the local server)' : ''))); }
  b.disabled = false; b.textContent = old;
}

window.trendsShow = () => {
  render();
  try { if (TR.scanned_at) localStorage.setItem(TR_SEEN, TR.scanned_at); } catch (_) {}
  badge();
};

window.trendsSetup = async () => {
  $('#tr-scan').onclick = () => scan(false);
  TR = await trLoad(); render(); badge(); toastFlashes();
  const local = TAURI() || location.protocol === 'http:';
  const stale = () => !TR.scanned_at || Date.now() - new Date(TR.scanned_at).getTime() > TR_STALE_MS;
  if (local && stale()) setTimeout(() => scan(true), 20000);   // after Update now has had its turn
  if (local) setInterval(() => { if (stale()) scan(true); }, 30 * 60e3);
};
