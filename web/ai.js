// Creator Pulse — AI connections: connect any model provider; Ask, Analyse and Studio use the default
// (or the one picked per request). Keys go to .env on this Mac and never come back to the page.
// Uses $, TAURI and openLink from app.js. Provider data goes in as text, never as HTML.

let AI = { default: null, providers: [] };

async function aiCall(action, args) {
  if (TAURI()) return TAURI().invoke('ai', { action, args: args || {} });
  const r = await fetch('/api/ai/' + action, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(args || {}) });
  if (!r.ok) throw new Error('The local server is not running (igaudit serve).');
  const j = await r.json(); if (j.error) throw new Error(j.error); return j;
}
async function aiRefresh() { try { AI = await aiCall('status'); } catch (_) {} return AI; }

async function aiSelect(sel) {
  if (!sel) return;
  await aiRefresh();
  const on = AI.providers.filter((p) => p.connected);
  const def = on.find((p) => p.default);
  const keep = sel.value;
  sel.replaceChildren(new Option(def ? `Default · ${def.name}` : 'No AI connected — Settings → AI connections', ''),
    ...on.filter((p) => !p.default).map((p) => new Option(p.name + (p.model ? ' · ' + p.model : ''), p.id)));
  if ([...sel.options].some((o) => o.value === keep)) sel.value = keep;
}
window.aiSelect = aiSelect;

const AI_GROUPS = [
  ['yours', 'Added by you'], ['cloud', 'Model makers'], ['gateway', 'Clouds & gateways — many models, one connection'], ['local', 'On this Mac — free & private'],
];

function aiCard(p) {
  const el = document.createElement('div'); el.className = 'ai-card';
  const h = document.createElement('h3');
  h.append(p.name, Object.assign(document.createElement('span'), { className: 'status' + (p.connected ? ' on' : ''), textContent: p.default ? 'Default' : p.connected ? 'Connected' : 'Not connected' }));
  el.append(h, Object.assign(document.createElement('div'), { className: 'muted', textContent: p.note }));
  if (p.oauth && !p.connected) el.append(Object.assign(document.createElement('div'), { className: 'tag', textContent: 'Sign in — no key to copy' }));
  if (p.connected) el.append(Object.assign(document.createElement('div'), { className: 'model', textContent: p.model ? 'Model: ' + p.model : 'Pick a model' }));
  const b = Object.assign(document.createElement('button'), { className: 'btn' + (p.connected ? ' ghost' : ''), type: 'button', textContent: p.connected ? 'Manage' : p.oauth ? 'Sign in' : 'Connect' });
  b.onclick = () => aiDialog(p);
  el.append(b);
  return el;
}

function aiCards() {
  // Connected AIs stay as cards; everything else is picked from one dropdown.
  const on = AI.providers.filter((p) => p.connected);
  const sel = $('#ai-pick');
  const keep = sel.value;
  const opts = [new Option(on.length ? 'Connect another AI…' : 'Choose an AI to connect…', '')];
  for (const [g, title] of AI_GROUPS) {
    const ps = AI.providers.filter((p) => p.group === g && !p.connected);
    if (!ps.length) continue;
    const og = document.createElement('optgroup'); og.label = title;
    og.append(...ps.map((p) => new Option(`${p.name} — ${p.note}${p.oauth ? ' (sign in)' : ''}`, p.id)));
    opts.push(og);
  }
  sel.replaceChildren(...opts);
  if ([...sel.options].some((o) => o.value === keep)) sel.value = keep;
  const go = () => { const p = AI.providers.find((x) => x.id === sel.value); if (p) aiDialog(p); };
  $('#ai-pick-go').onclick = go;
  sel.onchange = go;
  const nodes = [];
  if (on.length) {
    nodes.push(Object.assign(document.createElement('h3'), { className: 'ai-group', textContent: 'Connected' }));
    const grid = Object.assign(document.createElement('div'), { className: 'ai-grid' });
    grid.append(...on.map(aiCard)); nodes.push(grid);
  } else nodes.push(Object.assign(document.createElement('p'), { className: 'muted', textContent: 'No AI connected yet. Pick one above: Google Gemini has a generous free tier, and OpenRouter needs only a sign-in.' }));
  $('#ai-grid').replaceChildren(...nodes);
}
window.aiCardsShow = async () => { await aiRefresh(); aiCards(); };
document.addEventListener('DOMContentLoaded', () => {
  $('#ai-add-open').onclick = aiAddDialog;
});

function aiAddDialog() {
  const dlg = $('#ai-add-dlg');
  for (const f of ['name', 'base', 'key', 'header']) $('#ai-add-' + f).value = '';
  $('#ai-add-wire').value = 'openai'; $('#ai-add-status').textContent = '';
  $('#ai-add-go').onclick = async () => {
    $('#ai-add-status').textContent = 'Adding…';
    try {
      const j = await aiCall('add', { name: $('#ai-add-name').value, base: $('#ai-add-base').value, wire: $('#ai-add-wire').value,
        key: $('#ai-add-key').value, header: $('#ai-add-header').value });
      AI = j.status; aiCards(); aiSelect($('#st-provider'));
      dlg.close();
      const p = AI.providers.find((x) => x.id === j.id);
      if (p) aiDialog(p, j);
    } catch (e) { $('#ai-add-status').textContent = '✗ ' + (e.message || e); }
  };
  dlg.showModal(); $('#ai-add-name').focus();
}

function aiDialog(p, fresh) {
  const dlg = $('#ai-dlg');
  const busy = (t) => { $('#ai-status').textContent = t; };
  const after = async (status) => { if (status) AI = status; aiCards(); aiSelect($('#st-provider')); };
  $('#ai-title').textContent = (p.connected ? 'Manage ' : 'Connect ') + p.name;
  $('#ai-note').textContent = p.note + (p.needs_key ? '' : ' — no key needed; keep the app running while you use it.');
  $('#ai-key-row').hidden = !p.needs_key && p.id !== 'custom';
  $('#ai-key').value = ''; $('#ai-key').placeholder = p.connected ? 'Saved — paste a new key to replace it' : 'Paste your key';
  const help = $('#ai-key-help'); help.replaceChildren();
  if (p.key_url) {
    const a = Object.assign(document.createElement('a'), { href: '#', textContent: p.needs_key ? 'Get a key →' : 'Download →' });
    a.onclick = (e) => { e.preventDefault(); openLink(p.key_url); }; help.append(a);
  }
  $('#ai-base-row').hidden = !p.editable_base; $('#ai-base').value = p.base || ''; $('#ai-base').placeholder = p.base_hint || 'https://…/v1';
  $('#ai-signin-row').hidden = !p.oauth;
  $('#ai-signin').textContent = 'Sign in with ' + p.name;
  let poll = null;
  dlg.addEventListener('close', () => clearInterval(poll), { once: true });
  $('#ai-signin').onclick = async () => {
    busy('Opening your browser…');
    try {
      const { url } = await aiCall('signin', { id: p.id });
      openLink(url);
      busy('Waiting for you to approve in the browser…');
      clearInterval(poll);
      poll = setInterval(async () => {
        try {
          const j = await aiCall('signin_status');
          if (j.state === 'waiting') return;
          clearInterval(poll);
          if (j.state === 'ok') {
            await after(j.status); p = AI.providers.find((x) => x.id === p.id) || p;
            busy('✓ Signed in · loading models…');
            aiCall('models', { id: p.id }).then((m) => { fillModels(m.models); busy(`✓ Signed in · ${m.models.length} models — pick one below`); })
              .catch((e) => { fillModels([]); busy('✓ Signed in · type a model name below (' + (e.message || e) + ')'); });
          } else busy('✗ ' + j.state.replace(/^error: /, ''));
        } catch (e) { clearInterval(poll); busy('✗ ' + (e.message || e)); }
      }, 1500);
    } catch (e) { busy('✗ ' + (e.message || e)); }
  };
  busy(''); $('#ai-model-row').hidden = true; $('#ai-actions').hidden = !p.connected;
  const fillModels = (ms) => {
    $('#ai-models').replaceChildren(...ms.map((m) => new Option(m, m)));
    $('#ai-model').value = p.model || '';
    $('#ai-model-row').hidden = false; $('#ai-actions').hidden = false;
  };
  if (fresh) {
    fillModels(fresh.models || []);
    busy(fresh.models_error ? '⚠ Added, but listing models failed: ' + fresh.models_error + ' — type a model name'
      : `✓ Added · ${(fresh.models || []).length} models found — pick one below`);
  } else if (p.connected) aiCall('models', { id: p.id }).then((j) => fillModels(j.models)).catch(() => fillModels([]));
  $('#ai-save').onclick = async () => {
    busy('Saving…');
    try {
      const j = await aiCall('save', { id: p.id, key: $('#ai-key').value, base: $('#ai-base').value });
      $('#ai-key').value = ''; await after(j.status); p = AI.providers.find((x) => x.id === p.id) || p;
      fillModels(j.models);
      busy(j.models_error ? '⚠ Saved, but listing models failed: ' + j.models_error + ' — check the key, or type a model name'
        : j.models.length ? `✓ Saved · ${j.models.length} models found — pick one below` : '✓ Saved · type a model name below');
    } catch (e) { busy('✗ ' + (e.message || e)); }
  };
  $('#ai-use').onclick = async () => {
    const m = $('#ai-model').value.trim(); if (!m) { busy('Pick or type a model first'); return; }
    busy('Saving model…');
    try { const j = await aiCall('save', { id: p.id, model: m }); await after(j.status); busy('✓ Using ' + m + ' — press Test to check it'); }
    catch (e) { busy('✗ ' + (e.message || e)); }
  };
  $('#ai-test').onclick = async () => { busy('Testing…'); try { busy((await aiCall('test', { id: p.id })).message); } catch (e) { busy('✗ ' + (e.message || e)); } };
  $('#ai-default').onclick = async () => { try { await after(await aiCall('default', { id: p.id })); busy('✓ Now the default AI'); } catch (e) { busy('✗ ' + (e.message || e)); } };
  $('#ai-remove').textContent = p.custom ? 'Remove' : 'Disconnect';
  $('#ai-remove').onclick = async () => { try { await after(await aiCall('disconnect', { id: p.id })); dlg.close(); } catch (e) { busy('✗ ' + (e.message || e)); } };
  dlg.showModal();
}
