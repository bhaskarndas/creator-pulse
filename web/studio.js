// Creator Pulse — Studio: the instagram-agent-skill writers (Claude) and offline tools (igtools).
// Uses $, DATA, state and TAURI from app.js. Every value from data or Claude goes in as text, never as HTML.

(() => {
  const el = (tag, props = {}, ...kids) => { const e = Object.assign(document.createElement(tag), props); e.append(...kids.filter((k) => k != null)); return e; };

  // Desktop app: Tauri command. Browser: the local server's /api/studio routes.
  async function call(cmd, args, path, body) {
    if (TAURI()) return TAURI().invoke(cmd, args);
    const r = await fetch('/api/studio' + path, body === undefined ? { cache: 'no-store' } : {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
    });
    if (!r.ok) throw new Error('The local server is not running (igaudit serve).');
    const j = await r.json();
    if (j && j.error) throw new Error(j.error);
    return j;
  }

  let INFO = null;
  let writer = 'reel';
  let tool = 'hookscore';
  let last = null; // last write result

  const TOOLS = [
    { id: 'hookscore', label: 'Hook score', help: 'One hook per line. Ranked on length, specificity, stakes, front-loading and who it talks to.', ph: 'I lost $18,000 on one missing contract.\nNobody tells you your first 30 reels flop.' },
    { id: 'beats', label: 'Beat sheet', help: 'Your script, one beat per line. Timed at 165 words a minute unless you change it.', ph: 'I lost $18,000 on one missing contract.\nHere is the clause that cost me.\n…', opts: [['target', 'Target seconds', 'number', '30'], ['wpm', 'Words / min', 'number', '']] },
    { id: 'humanize', label: 'Humanize', help: 'Strips invisible characters, em dashes and AI-sounding words, then scores the draft before and after.', ph: 'Paste a caption, script or DM…' },
    { id: 'detect', label: 'AI check', help: 'Five local checks a detector keys on. Nothing is uploaded; this is not GPTZero.', ph: 'Paste a draft…' },
    { id: 'caption', label: 'Caption lint', help: 'Shows what the feed shows before "… more" and checks the hashtags, the ask and your search terms.', ph: 'Paste the caption…', opts: [['keywords', 'Search terms (comma-separated)', 'text', '']] },
    { id: 'swipe', label: 'Swipe file', help: 'Tab-separated rows you collected: account, followers, median, views, hook (header row optional). Ranked by how far each reel beat its own account.', ph: 'account\tfollowers\tmedian\tviews\thook\n@someone\t48000\t11000\t412000\tnobody tells you your first 30 flop' },
  ];

  // ---------- shared renderers ----------
  const verdictTag = (v) => el('span', { className: 'st-tag v-' + String(v).toLowerCase(), textContent: v });
  const scoreBar = (s) => { const b = el('span', { className: 'st-bar' }); b.append(el('i', { style: `width:${Math.max(0, Math.min(100, s))}%` })); return b; };

  function hookList(hooks) {
    if (!hooks || !hooks.length) return el('p', { className: 'muted', textContent: 'No hooks marked in this draft.' });
    const ol = el('ol', { className: 'st-hooks' });
    for (const h of hooks) {
      const checks = el('div', { className: 'st-checks' });
      for (const [k, c] of Object.entries(h.checks)) checks.append(el('span', { title: c.detail, textContent: `${k} ${Math.round(c.score)}` }));
      ol.append(el('li', {},
        el('div', { className: 'st-row' }, el('b', { textContent: h.hook }), el('span', { className: 'st-score' }, String(h.score), ' ', verdictTag(h.verdict))),
        scoreBar(h.score), checks,
        ...h.flags.map((f) => el('p', { className: 'st-flag', textContent: f })),
        h.verdict !== 'STRONG' ? el('p', { className: 'muted', textContent: `Weakest: ${h.weakest} — ${h.checks[h.weakest].detail}` }) : null));
    }
    return ol;
  }

  function detectPanel(d, title) {
    const box = el('div', { className: 'st-detect' });
    box.append(el('div', { className: 'st-row' }, el('b', { textContent: title || 'Human score' }), el('span', { className: 'st-score' }, String(d.human_score), ' ', verdictTag(d.verdict))), scoreBar(d.human_score));
    const ul = el('ul', { className: 'st-list' });
    for (const [k, c] of Object.entries(d.checks)) ul.append(el('li', {}, el('b', { textContent: `${k} ${Math.round(c.score)}` }), ' ', c.detail));
    box.append(ul);
    return box;
  }

  function polishPanel(p) {
    const r = p.report;
    const removed = ['invisible', 'typographic', 'lexical'].reduce((s, k) => s + r[k].reduce((t, h) => t + h.count, 0), 0);
    const out = el('div');
    out.append(el('p', {}, el('b', { textContent: `${p.detect_before.human_score} → ${p.detect_after.human_score}` }), ` human score after cleaning · ${removed} machine artefact${removed === 1 ? '' : 's'} removed`));
    const changes = [...r.typographic.map((h) => `${h.count}× ${h.name} → ${h.to}`), ...r.lexical.map((h) => `${h.count}× "${h.find}" → ${h.replace}`), ...r.invisible.map((h) => `${h.count}× ${h.name}`)];
    if (changes.length) out.append(el('details', {}, el('summary', { textContent: 'What changed' }), el('ul', { className: 'st-list' }, ...changes.map((t) => el('li', { textContent: t })))));
    if (r.structures.length) {
      out.append(el('h3', { textContent: 'Rewrite these yourself' }));
      out.append(el('ul', { className: 'st-list' }, ...r.structures.map((s) => el('li', {}, el('b', { textContent: s.name }), ' — ', s.fix))));
    }
    out.append(detectPanel(p.detect_after, 'After cleaning'));
    return out;
  }

  // ---------- Write ----------
  function handles() {
    const set = new Set();
    for (const m of (DATA && DATA.months) || []) for (const a of m.accounts || []) if (a.username) set.add(a.username);
    return [...set];
  }

  function writersView() {
    $('#st-writers').replaceChildren(...INFO.writers.map((w) => {
      const b = el('button', { type: 'button', className: 'st-writer', role: 'radio' }, el('b', { textContent: w.label }), el('span', { textContent: w.about }));
      b.setAttribute('aria-checked', String(w.id === writer));
      b.onclick = () => { writer = w.id; writersView(); };
      return b;
    }));
    const hs = handles();
    const sel = $('#st-handle');
    const cur = sel.value || (state.handle !== 'all' ? state.handle : hs[0] || 'all');
    sel.replaceChildren(...hs.map((h) => el('option', { value: h, textContent: '@' + h })), el('option', { value: 'all', textContent: 'All handles' }));
    sel.value = [...hs, 'all'].includes(cur) ? cur : 'all';
    $('#st-voice-note').textContent = INFO.voice.saved ? 'Using your saved voice.' : 'Tip: fill in Voice first, drafts sound like you.';
  }

  function showResult(res) {
    last = res;
    $('#st-result').hidden = false;
    const w = INFO.writers.find((x) => x.id === res.writer);
    $('#st-out-title').textContent = `${w ? w.label : 'Draft'} · ${res.handle}` + (res.model ? ` · ${res.model}` : '');
    $('#st-draft').value = res.draft;
    showChecks(res);
  }

  function showChecks(c) {
    last = last || {};
    $('#st-hooks').replaceChildren(hookList(c.hooks));
    $('#st-polish').replaceChildren(polishPanel(c.polish));
    last.polish = c.polish; last.hooks = c.hooks;
  }

  function writeSetup() {
    $('#st-go').onclick = async () => {
      const go = $('#st-go'); go.disabled = true;
      $('#st-status').textContent = 'Writing… (up to a minute)';
      try {
        const args = { writer, handle: $('#st-handle').value, brief: $('#st-brief').value, provider: $('#st-provider').value };
        const res = await call('studio_write', args, '/write', args);
        showResult(res);
        $('#st-status').textContent = '';
        $('#st-result').scrollIntoView({ behavior: 'smooth', block: 'start' });
      } catch (e) {
        $('#st-status').textContent = 'Couldn\'t write it: ' + (e.message || e) + (location.protocol === 'https:' ? ' (Studio writing works in the desktop app or the local server.)' : '');
      }
      go.disabled = false;
    };
    $('#st-use-clean').onclick = () => { if (last) { $('#st-draft').value = last.polish.text; $('#st-recheck').click(); } };
    $('#st-recheck').onclick = async () => {
      try { showChecks(await call('studio_check', { draft: $('#st-draft').value }, '/check', { draft: $('#st-draft').value })); }
      catch (e) { $('#st-status').textContent = String(e.message || e); }
    };
    $('#st-copy').onclick = async () => {
      try { await navigator.clipboard.writeText($('#st-draft').value); $('#st-copy').textContent = 'Copied'; }
      catch (_) { $('#st-draft').select(); document.execCommand('copy'); $('#st-copy').textContent = 'Copied'; }
      setTimeout(() => { $('#st-copy').textContent = 'Copy'; }, 1500);
    };
  }

  // ---------- Tools ----------
  function toolsView() {
    $('#st-toolpick').replaceChildren(...TOOLS.map((t) => {
      const b = el('button', { type: 'button', role: 'tab', textContent: t.label });
      b.setAttribute('aria-selected', String(t.id === tool));
      b.onclick = () => { tool = t.id; toolsView(); $('#st-tool-out').replaceChildren(); };
      return b;
    }));
    const t = TOOLS.find((x) => x.id === tool);
    $('#st-tool-help').textContent = t.help;
    $('#st-tool-in').placeholder = t.ph;
    $('#st-tool-opts').replaceChildren(...(t.opts || []).map(([id, lbl, type, val]) =>
      el('label', {}, lbl + ' ', el('input', { id: 'st-opt-' + id, type, value: val, className: 'st-input' }))));
  }

  function toolResult(name, r) {
    const out = [];
    if (name === 'hookscore') out.push(el('section', { className: 'card' }, el('h2', { textContent: 'Ranking' }), hookList(r.hooks),
      el('p', { className: 'muted', textContent: 'Shoot the top one. If the top one is under 50, none of these are the hook.' })));
    if (name === 'beats') {
      const tb = el('table', { className: 'st-table' }, el('thead', {}, el('tr', {}, ...['Start', 'Secs', '', 'Beat'].map((h) => el('th', { textContent: h })))));
      const body = el('tbody');
      for (const b of r.beats) {
        const s = b.start; const tc = `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, '0')}`;
        body.append(el('tr', {}, el('td', { textContent: tc }), el('td', { textContent: b.dur.toFixed(1) }), el('td', {}, b.label ? el('span', { className: 'st-tag', textContent: b.label }) : ''),
          el('td', {}, b.text, ...b.flags.map((f) => el('div', { className: 'st-flag', textContent: '^ ' + f })))));
      }
      tb.append(body);
      out.push(el('section', { className: 'card' }, el('h2', { textContent: `Beat sheet · ${r.total_words} words · ~${r.total_seconds}s` }), tb,
        el('ul', { className: 'insights' }, ...r.notes.map((t) => el('li', { textContent: t })))));
    }
    if (name === 'humanize') {
      const ta = el('textarea', { className: 'st-out', rows: 10, value: r.text });
      const copy = el('button', { className: 'btn ghost', type: 'button', textContent: 'Copy' });
      copy.onclick = async () => { try { await navigator.clipboard.writeText(ta.value); copy.textContent = 'Copied'; } catch (_) { ta.select(); } };
      out.push(el('section', { className: 'card' }, el('div', { className: 'st-row' }, el('h2', { textContent: 'Cleaned text' }), copy), ta));
      out.push(el('section', { className: 'card' }, el('h2', { textContent: 'AI check' }), polishPanel(r)));
    }
    if (name === 'detect') out.push(el('section', { className: 'card' }, el('h2', { textContent: 'AI check' }), detectPanel(r)));
    if (name === 'caption') {
      const ul = el('ul', { className: 'st-list' }, ...r.checks.map((c) => el('li', {}, el('span', { className: 'st-tag v-' + c.status.toLowerCase(), textContent: c.status }), ' ', el('b', { textContent: c.check }), ' ', c.detail)));
      out.push(el('section', { className: 'card' },
        el('div', { className: 'st-row' }, el('h2', { textContent: 'Caption lint' }), verdictTag(r.verdict)),
        el('p', { className: 'muted', textContent: `What the feed shows (${r.truncate_at} characters):` }),
        el('div', { className: 'st-feed' }, r.visible, r.truncated ? el('span', { className: 'muted', textContent: '… more' }) : null),
        ul));
    }
    if (name === 'swipe') {
      const tb = el('table', { className: 'st-table' }, el('thead', {}, el('tr', {}, ...['Multiple', 'Hook score', 'Formula', 'Account', 'Views', 'Hook'].map((h) => el('th', { textContent: h })))));
      const body = el('tbody');
      for (const x of r.reels) body.append(el('tr', {},
        el('td', { textContent: x.outlier ? x.outlier.toFixed(1) + '×' : '?' }), el('td', { textContent: Math.round(x.hook_score) }),
        el('td', { textContent: (x.formula_id ? '#' + x.formula_id + ' ' : '') + x.formula }), el('td', { textContent: x.account || '' }),
        el('td', { textContent: Number(x.views).toLocaleString('en-IN') }), el('td', { textContent: x.hook })));
      tb.append(body);
      const ta = el('textarea', { className: 'st-out', rows: 8, value: r.markdown });
      out.push(el('section', { className: 'card' }, el('h2', { textContent: `Swipe file · ${r.n} reels · ${r.accounts} accounts · baseline: ${r.baseline}` }), tb,
        el('p', { className: 'muted', textContent: `Top third by multiple: ${r.top_formulas.slice(0, 4).map(([n, c]) => `${n} ×${c}`).join(', ') || '—'}. Unclassified: ${r.unclassified} of ${r.n}.` }),
        el('details', {}, el('summary', { textContent: 'Markdown to save' }), ta)));
    }
    return out;
  }

  function toolsSetup() {
    $('#st-tool-go').onclick = async () => {
      const input = { text: $('#st-tool-in').value };
      for (const o of document.querySelectorAll('#st-tool-opts input')) {
        const k = o.id.replace('st-opt-', ''); if (o.value === '') continue;
        input[k] = o.type === 'number' ? Number(o.value) : o.value;
      }
      $('#st-tool-status').textContent = '';
      const ran = tool; // the picker can change while this runs
      try {
        const r = await call('studio_tool', { tool: ran, input }, '/tool', { tool: ran, input });
        if (ran === tool) $('#st-tool-out').replaceChildren(...toolResult(ran, r));
      } catch (e) { if (ran === tool) { $('#st-tool-status').textContent = String(e.message || e); $('#st-tool-out').replaceChildren(); } }
    };
  }

  // ---------- Voice ----------
  function voiceSetup() {
    $('#st-voice-text').value = INFO.voice.text;
    $('#st-voice-path').textContent = `Saved at ${INFO.voice.path}.`;
    $('#st-voice-save').onclick = async () => {
      const text = $('#st-voice-text').value;
      try {
        await call('studio_voice', { text }, '/voice', { text });
        INFO.voice = { ...INFO.voice, text, saved: true };
        $('#st-voice-status').textContent = 'Saved.'; writersView();
      } catch (e) { $('#st-voice-status').textContent = 'Couldn\'t save: ' + (e.message || e); }
    };
  }

  function tabs(name) {
    for (const b of document.querySelectorAll('#st-tabs button')) b.setAttribute('aria-selected', String(b.dataset.tab === name));
    for (const t of ['write', 'tools', 'voice']) $('#st-' + t).hidden = t !== name;
  }

  window.studioShow = async () => {
    if (!INFO) {
      try { INFO = await call('studio_info', {}, ''); }
      catch (e) {
        $('#st-write').replaceChildren(el('div', { className: 'empty', textContent: 'Studio needs the desktop app or the local server (./target/release/igaudit serve). ' + (e.message || '') }));
        return;
      }
      for (const b of document.querySelectorAll('#st-tabs button')) b.onclick = () => tabs(b.dataset.tab);
      writeSetup(); toolsSetup(); voiceSetup();
    }
    writersView(); toolsView();
    if (window.aiSelect) window.aiSelect($('#st-provider'));
  };
})();
