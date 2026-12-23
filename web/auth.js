// Creator Pulse — sign-in screen. Email/password and Google work out of the box; other providers and
// phone switch on when their keys are in .env. The session token lives in this browser/app only.
(() => {
  const $ = (q) => document.querySelector(q);
  const T = () => window.__TAURI__ && window.__TAURI__.core;
  const KEY = 'cpSession';
  const tok = () => { try { return localStorage.getItem(KEY) || ''; } catch (_) { return ''; } };
  const setTok = (t) => { try { t ? localStorage.setItem(KEY, t) : localStorage.removeItem(KEY); } catch (_) {} };
  let ST = { methods: [] }, signUp = false, phoneTo = '';

  async function call(action, args) {
    if (T()) return T().invoke('auth', { action, args: args || {} });
    const r = await fetch('/api/auth/' + action, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(args || {}) });
    if (!r.ok) throw new Error('Sign-in needs the desktop app or the local server.');
    const j = await r.json(); if (j.error) throw new Error(j.error); return j;
  }
  const msg = (t, info, id) => { const m = $(id || '#auth-msg'); m.textContent = t || ''; m.classList.toggle('info', !!info); };

  function mode(up) {
    signUp = up;
    $('#auth-title').textContent = up ? 'Create your account' : 'Welcome back';
    $('#auth-sub').textContent = up ? 'Already have an account?' : 'New to Creator Pulse?';
    $('#auth-switch').textContent = up ? 'Sign in' : 'Create an account';
    $('#auth-name-row').hidden = !up;
    $('#auth-go').textContent = up ? 'Create account' : 'Sign in';
    $('#auth-pw').autocomplete = up ? 'new-password' : 'current-password';
    msg('');
  }

  function done(r) {
    setTok(r.token);
    $('#auth').hidden = true;
    account({ signed_in: true, user: r.user });
  }

  function account(s) {
    const who = $('#acct-who'); if (!who) return;
    who.textContent = s.signed_in && s.user ? `${s.user.name || ''} ${s.user.email && !s.user.email.endsWith('@phone') ? '· ' + s.user.email : ''}`.trim() : 'Not signed in';
  }

  function show() {
    $('#auth').hidden = false;
    mode(!ST.has_account);
    for (const b of document.querySelectorAll('.auth-grid .ab')) {
      const m = (ST.methods || []).find((x) => x.id === b.dataset.m);
      b.classList.toggle('off', !(m && m.enabled));
      b.title = m && m.enabled ? '' : (m && m.note) || 'Not set up yet';
    }
    setTimeout(() => $(ST.has_account ? '#auth-email' : '#auth-name').focus(), 50);
  }

  async function provider(id) {
    const m = (ST.methods || []).find((x) => x.id === id);
    if (id === 'phone') { if (!m || !m.enabled) return msg('Phone sign-in needs a Twilio Verify account: add TWILIO_ACCOUNT_SID, TWILIO_AUTH_TOKEN and TWILIO_VERIFY_SID to .env.'); return phone(); }
    if (id === 'apple') return msg('Sign in with Apple needs an Apple Developer account ($99/year). It will switch on once that is set up.');
    if (id === 'passkey') return msg('Passkeys and Touch ID are coming in a later version.', true);
    if (!m || !m.enabled) return msg(`${m ? m.name : id} sign-in isn't set up yet: add AUTH_${id.toUpperCase()}_CLIENT_ID and AUTH_${id.toUpperCase()}_CLIENT_SECRET to .env (redirect URL http://127.0.0.1:8766/callback).`);
    msg(`Finish signing in with ${m.name} in your browser…`, true);
    try { done(await call('oauth', { provider: id })); } catch (e) { msg(e.message || String(e)); }
  }

  function phone() {
    $('#auth-home').hidden = true; $('#auth-phone').hidden = false;
    $('#auth-ph-1').hidden = false; $('#auth-ph-2').hidden = true; msg('', false, '#auth-pmsg');
    setTimeout(() => $('#auth-tel').focus(), 50);
  }
  async function sendCode(channel) {
    phoneTo = $('#auth-cc').value + $('#auth-tel').value.replace(/\D/g, '');
    msg('Sending…', true, '#auth-pmsg');
    try {
      await call('phone_start', { number: phoneTo, channel });
      $('#auth-to').textContent = phoneTo; $('#auth-ph-1').hidden = true; $('#auth-ph-2').hidden = false;
      msg('', false, '#auth-pmsg'); setTimeout(() => $('#auth-code').focus(), 50);
    } catch (e) { msg(e.message || String(e), false, '#auth-pmsg'); }
  }

  async function init() {
    $('#auth-switch').onclick = (e) => { e.preventDefault(); mode(!signUp); };
    $('#auth-privacy').onclick = (e) => { e.preventDefault(); if (window.openLink) window.openLink('https://github.com/bhaskarndas/creator-pulse/blob/main/PRIVACY.md'); };
    for (const b of document.querySelectorAll('.auth-grid .ab')) b.onclick = () => provider(b.dataset.m);
    $('#auth-form').onsubmit = async (e) => {
      e.preventDefault();
      const go = $('#auth-go'); go.disabled = true; msg(signUp ? 'Creating your account…' : 'Signing in…', true);
      try {
        const r = signUp
          ? await call('signup', { name: $('#auth-name').value, email: $('#auth-email').value, password: $('#auth-pw').value })
          : await call('login', { email: $('#auth-email').value, password: $('#auth-pw').value });
        $('#auth-pw').value = ''; done(r);
      } catch (err) { msg(err.message || String(err)); }
      go.disabled = false;
    };
    $('#auth-back').onclick = (e) => { e.preventDefault(); $('#auth-phone').hidden = true; $('#auth-home').hidden = false; };
    $('#auth-sms').onclick = () => sendCode('sms');
    $('#auth-wa').onclick = () => sendCode('whatsapp');
    $('#auth-verify').onclick = async () => {
      msg('Checking…', true, '#auth-pmsg');
      try { done(await call('phone_verify', { number: phoneTo, code: $('#auth-code').value })); $('#auth-phone').hidden = true; $('#auth-home').hidden = false; }
      catch (e) { msg(e.message || String(e), false, '#auth-pmsg'); }
    };
    const out = $('#acct-out');
    if (out) out.onclick = async () => { try { await call('logout', { token: tok() }); } catch (_) {} setTok(''); ST = await call('status', {}); account(ST); show(); };

    try { ST = await call('status', { token: tok() }); }
    catch (_) { return; } // hosted copy (no backend): no sign-in to enforce
    account(ST);
    if (!ST.signed_in) show();
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init); else init();
})();
