// Creator Pulse — sign-in screen. Passkeys, email/password and Google work out of the box; GitHub,
// LinkedIn and phone switch on when their keys are in .env. The session token lives in this browser/app only.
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
    const pks = (s.user && s.user.passkeys) || [];
    who.textContent = s.signed_in && s.user ? `${s.user.name || ''} ${s.user.email && !s.user.email.endsWith('@phone') ? '· ' + s.user.email : ''}${pks.length ? ' · ' + pks.length + ' passkey' + (pks.length > 1 ? 's' : '') : ''}`.trim() : 'Not signed in';
  }

  function show() {
    $('#auth').hidden = false;
    mode(!ST.has_account);
    for (const b of document.querySelectorAll('#auth-home .ab')) {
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
    if (id === 'passkey') return passkeyLogin();
    if (!m || !m.enabled) return msg(`${m ? m.name : id} sign-in isn't set up yet: add AUTH_${id.toUpperCase()}_CLIENT_ID and AUTH_${id.toUpperCase()}_CLIENT_SECRET to .env (redirect URL http://127.0.0.1:8766/callback).`);
    msg(`Finish signing in with ${m.name} in your browser…`, true);
    try { done(await call('oauth', { provider: id })); } catch (e) { msg(e.message || String(e)); }
  }

  // ----- passkeys (WebAuthn) -----
  const b64u = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const unb64u = (s) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/') + '==='.slice((s.length + 3) % 4)), (c) => c.charCodeAt(0));
  function pkReady() {
    if (!window.PublicKeyCredential || !navigator.credentials) return 'This window can\'t use passkeys. Open Creator Pulse in Chrome or Safari at http://localhost:8125 to use one.';
    if (location.hostname !== 'localhost') return `Passkeys need the address http://localhost:${location.port || 80} (not ${location.hostname}). Open that and try again.`;
    return '';
  }
  async function passkeyLogin() {
    const bad = pkReady(); if (bad) return msg(bad);
    if (!(ST.methods || []).some((m) => m.id === 'passkey' && m.has_any)) return msg('No passkey added yet. Sign in once another way, then go to Settings → Account → Add a passkey.', true);
    msg('Confirm with Touch ID, your phone or your security key…', true);
    try {
      const c = await call('passkey_challenge', {});
      const cred = await navigator.credentials.get({ publicKey: { challenge: unb64u(c.challenge), rpId: 'localhost', userVerification: 'preferred', timeout: 120000 } });
      const r = cred.response;
      done(await call('passkey_login', { id: cred.id, authenticator_data: b64u(r.authenticatorData), client_data: b64u(r.clientDataJSON), signature: b64u(r.signature) }));
    } catch (e) { msg(e.name === 'NotAllowedError' ? 'Passkey sign-in was cancelled.' : (e.message || String(e))); }
  }
  async function passkeyAdd() {
    const bad = pkReady(); if (bad) return alert(bad);
    try {
      const c = await call('passkey_challenge', { token: tok() });
      if (!c.user) return alert('Sign in first, then add a passkey.');
      const cred = await navigator.credentials.create({ publicKey: {
        challenge: unb64u(c.challenge), rp: { id: 'localhost', name: c.rp_name },
        user: { id: unb64u(c.user.id), name: c.user.name, displayName: c.user.display || c.user.name },
        pubKeyCredParams: [{ type: 'public-key', alg: -7 }],
        authenticatorSelection: { residentKey: 'required', userVerification: 'preferred' },
        excludeCredentials: (c.exclude || []).map((id) => ({ type: 'public-key', id: unb64u(id) })), timeout: 120000 } });
      const r = cred.response;
      if (!r.getPublicKey) return alert('This browser is too old for passkeys. Update Chrome or Safari.');
      const ua = navigator.userAgent;
      const label = /Mac/.test(ua) ? 'Mac passkey' : /Android/.test(ua) ? 'Android passkey' : /iPhone|iPad/.test(ua) ? 'iPhone passkey' : /Windows/.test(ua) ? 'Windows Hello' : 'Passkey';
      await call('passkey_register', { token: tok(), id: cred.id, public_key: b64u(r.getPublicKey()), algorithm: r.getPublicKeyAlgorithm(),
        authenticator_data: b64u(r.getAuthenticatorData()), client_data: b64u(r.clientDataJSON), label });
      ST = await call('status', { token: tok() }); account(ST);
      alert('Passkey added. Next time, choose "Sign in with a passkey".');
    } catch (e) { if (e.name !== 'NotAllowedError') alert(e.name === 'InvalidStateError' ? 'This device already has a passkey for Creator Pulse.' : (e.message || String(e))); }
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
    for (const b of document.querySelectorAll('#auth-home .ab')) b.onclick = () => provider(b.dataset.m);
    const pkb = $('#acct-pk'); if (pkb) pkb.onclick = passkeyAdd;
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
