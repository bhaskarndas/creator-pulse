// Creator Pulse — Threads page. Uses $, TAURI, n, label, delta, chart, COL and openLink from app.js.
// Everything from the API goes in as text, never as HTML.
(() => {
  let TH = { configured: false, months: [] }, thMonth = null, thUser = null;

  window.threadsLoad = async () => {
    if (TAURI()) { try { TH = await TAURI().invoke('get_threads'); } catch (_) {} }
    else { try { const r = await fetch('/api/threads', { cache: 'no-store' }); if (r.ok) TH = await r.json(); } catch (_) {} }
    window.THREADS = TH;
  };

  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
  const num = (x) => (x == null ? null : +x);

  window.threadsShow = async () => {
    await window.threadsLoad();
    const all = TH.months || [];
    const users = [...new Set(all.map((m) => m.account.username || ''))];
    if (!users.includes(thUser)) thUser = users[0];
    const list = all.filter((m) => (m.account.username || '') === thUser);
    const has = list.length > 0;
    $('#th-body').hidden = !has; $('#th-connect').hidden = has; $('#th-month-wrap').hidden = !has;
    $('#th-acct-wrap').hidden = users.length < 2;
    const as = $('#th-acct');
    as.replaceChildren(...users.map((u) => new Option('@' + u, u)));
    as.value = thUser || ''; as.onchange = () => { thUser = as.value; window.threadsShow(); };
    if (!has) { $('#th-account').textContent = ''; return; }
    if (!thMonth || !list.some((m) => m.month === thMonth)) thMonth = list[list.length - 1].month;
    const sel = $('#th-month');
    sel.replaceChildren(...[...list].reverse().map((m) => new Option(label(m.month), m.month)));
    sel.value = thMonth; sel.onchange = () => { thMonth = sel.value; window.threadsShow(); };
    const i = list.findIndex((m) => m.month === thMonth);
    const m = list[i], prev = i > 0 ? list[i - 1] : null;
    const t = m.totals || {}, pt = (prev && prev.totals) || {};
    $('#th-account').textContent = '· @' + (m.account.username || '');

    const b = (x) => el('b', null, x);
    const hp = el('p');
    hp.append('In ', b(label(m.month)), ', your Threads posts were seen ', b(n(num(t.views))), ' times, with ', b(n(num(t.engagements))), ' likes, replies, reposts and quotes across ', b(n(num(t.posts))), ' posts.');
    const best = (m.posts || [])[0];
    if (best) hp.append(' Top post: ', b(n(num(best.views))), ' views.');
    $('#th-hero').replaceChildren(hp);

    const tiles = [
      ['Followers', t.followers != null ? n(+t.followers) : '—', ''],
      ['Views', n(num(t.views)), delta(t.views, pt.views)],
      ['Likes', n(num(t.likes)), delta(t.likes, pt.likes)],
      ['Replies', n(num(t.replies)), delta(t.replies, pt.replies)],
      ['Reposts · quotes', `${n(num(t.reposts))} · ${n(num(t.quotes))}`, ''],
      ['Engagement rate', t.engagement_rate != null ? (+t.engagement_rate).toFixed(2) + '%' : '—', 'of views'],
    ];
    $('#th-tiles').replaceChildren(...tiles.map(([l, v, d]) => {
      const e = el('div', 'tile');
      e.append(el('div', 'lbl', l), el('div', 'val', v));
      const dd = el('div', 'delta muted');
      if (d && d.startsWith('<span')) { const tmp = document.createElement('div'); tmp.innerHTML = d; e.append(tmp.firstChild); } else { dd.textContent = d; e.append(dd); } // delta() returns our own fixed markup
      return e;
    }));

    const c = COL();
    const days = m.daily || [];
    chart('th-daily', { type: 'bar', data: { labels: days.map((d) => d.date.slice(5)), datasets: [{ label: 'Views', data: days.map((d) => d.views || 0), backgroundColor: c.royal, borderRadius: 3 }] },
      options: { plugins: { legend: { display: false } } } });
    const WD = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'], acc = WD.map(() => [0, 0]);
    for (const p of m.posts || []) { if (!p.published) continue; const w = (new Date(p.published + 'T00:00:00').getDay() + 6) % 7; acc[w][0] += +p.views || 0; acc[w][1]++; }
    chart('th-weekday', { type: 'bar', data: { labels: WD, datasets: [{ label: 'Avg views per post', data: acc.map(([s, k]) => (k ? Math.round(s / k) : 0)), backgroundColor: c.navy, borderRadius: 6 }] },
      options: { plugins: { legend: { display: false } } } });
    chart('th-eng', { type: 'doughnut', data: { labels: ['Likes', 'Replies', 'Reposts', 'Quotes'], datasets: [{ data: [t.likes || 0, t.replies || 0, t.reposts || 0, t.quotes || 0], backgroundColor: [c.royal, c.navy, c.sky, c.muted] }] } });

    $('#th-posts').replaceChildren(...(m.posts || []).slice(0, 8).map((p) => {
      const e = el('div', 'post');
      e.append(el('span', 'tag Post', p.published || 'Post'));
      if (p.text) e.append(el('p', 'cap', p.text));
      const nums = el('div', 'nums');
      for (const [k, v] of [['Views', n(num(p.views))], ['Likes', n(num(p.likes))], ['Replies', n(num(p.replies))], ['Reposts', n(num(p.reposts))]]) {
        const sp = el('span'); sp.append(k + ' ', el('b', null, v)); nums.append(sp);
      }
      e.append(nums);
      if (/^https:\/\/(www\.)?threads\.(net|com)\//.test(p.url || '')) {
        const a = el('a', null, 'Open on Threads →'); a.href = '#'; a.onclick = (ev) => { ev.preventDefault(); openLink(p.url); }; e.append(a);
      }
      return e;
    }));
    $('#th-footer').textContent = `Data ${m.period.start} to ${m.period.end} from the Threads API, fetched ${new Date(m.fetched_at).toLocaleString('en-IN')}.`;
  };
})();
