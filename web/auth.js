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

  let mfaTicket = '';
  function done(r) {
    if (r.need_2fa) {
      mfaTicket = r.ticket;
      for (const id of ['#auth-home', '#auth-phone']) { const e = $(id); if (e) e.hidden = true; }
      $('#auth-2fa').hidden = false; msg('', false, '#auth-2fa-msg');
      const c = $('#auth-2fa-code'); c.value = ''; c.maxLength = 6; c.placeholder = '••••••'; c.focus();
      return;
    }
    const f = $('#auth-2fa'); if (f) f.hidden = true;
    $('#auth-home').hidden = false;
    setTok(r.token);
    $('#auth').hidden = true;
    account({ signed_in: true, user: r.user });
  }

  function account(s) {
    const who = $('#acct-who'); if (!who) return;
    const pks = (s.user && s.user.passkeys) || [];
    mfaRow(s);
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

  // ----- two-step verification -----
  window.mfaBadge = async () => {
    const el = $('#set-mfa-badge'); if (!el) return;
    try { ST = await call('status', { token: tok() }); } catch (_) {}
    const m = ST && ST.signed_in && ST.user ? ST.user.mfa || {} : null;
    el.textContent = m ? (m.enabled ? 'On' : 'Off') : '';
    el.classList.toggle('on', !!(m && m.enabled));
  };
  function mfaRow(s) {
    const who = $('#mfa-who'), btns = $('#mfa-btns'); if (!who || !btns) return;
    const m = s.signed_in && s.user ? s.user.mfa || {} : null;
    const b = (t, fn, ghost = true) => { const e = document.createElement('button'); e.type = 'button'; e.className = 'btn' + (ghost ? ' ghost' : ''); e.textContent = t; e.onclick = fn; return e; };
    if (!m) { who.textContent = 'Sign in to manage it.'; btns.replaceChildren(); return; }
    if (m.enabled) {
      const since = m.since ? new Date(m.since).toLocaleDateString('en-IN', { day: 'numeric', month: 'short', year: 'numeric' }) : '';
      who.textContent = `On since ${since} · ${m.backup_left} backup code${m.backup_left === 1 ? '' : 's'} left${m.backup_left <= 2 ? ' (make new ones)' : ''}. Passkey sign-ins skip the code.`;
      btns.replaceChildren(b('Change authenticator', () => mfaOpen('change')), b('New backup codes', () => mfaOpen('backup')), b('Turn off', () => mfaOpen('off')));
    } else {
      who.textContent = 'Off. Ask for a code from an authenticator app at every sign-in.';
      btns.replaceChildren(b('Turn on', () => mfaOpen('on'), false));
    }
  }
  let mfaMode = '';
  const steps = (k) => { for (const x of ['code', 'scan', 'codes']) $('#mfa-step-' + x).hidden = x !== k; msg('', false, '#mfa-msg'); };
  function mfaOpen(kind) {
    mfaMode = kind;
    $('#mfa-title').textContent = { on: 'Turn on two-step verification', change: 'Change authenticator app', backup: 'New backup codes', off: 'Turn off two-step verification' }[kind];
    if (kind === 'on') mfaScan('');
    else {
      steps('code'); $('#mfa-cur').value = '';
      $('#mfa-code-note').textContent = { change: 'First, a code from your current authenticator app (or a backup code).', backup: 'Enter a code from your authenticator app. Your old backup codes stop working.', off: 'Enter a code from your authenticator app (or a backup code). Sign-in will then need only your password, Google or passkey.' }[kind];
      $('#mfa-cur-go').textContent = kind === 'off' ? 'Turn off' : 'Continue';
    }
    $('#mfa-dlg').showModal();
  }
  async function mfaScan(code) {
    try {
      const r = await call('mfa_setup', { token: tok(), code });
      $('#mfa-qr').innerHTML = r.qr_svg; // SVG generated by our own server from the otpauth link
      $('#mfa-key').textContent = r.secret; $('#mfa-new').value = '';
      steps('scan'); $('#mfa-new').focus();
    } catch (e) { msg(e.message || String(e), false, '#mfa-msg'); }
  }
  function showCodes(list) {
    $('#mfa-codes').textContent = list.join('\n');
    steps('codes');
  }
  async function refresh() { try { ST = await call('status', { token: tok() }); account(ST); } catch (_) {} }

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
    // two-step at sign-in
    let backupMode = false;
    $('#auth-2fa-back').onclick = (e) => { e.preventDefault(); $('#auth-2fa').hidden = true; $('#auth-home').hidden = false; mfaTicket = ''; };
    $('#auth-2fa-alt').onclick = (e) => {
      e.preventDefault(); backupMode = !backupMode; const c = $('#auth-2fa-code');
      c.maxLength = backupMode ? 11 : 6; c.placeholder = backupMode ? 'xxxxx-xxxxx' : '••••••'; c.inputMode = backupMode ? 'text' : 'numeric'; c.value = ''; c.focus();
      e.target.textContent = backupMode ? 'Use the authenticator app instead' : 'Use a backup code instead';
    };
    const verify2 = async () => {
      msg('Checking…', true, '#auth-2fa-msg');
      try { done(await call('mfa_verify', { ticket: mfaTicket, code: $('#auth-2fa-code').value })); }
      catch (e) { msg(e.message || String(e), false, '#auth-2fa-msg'); if (/sign in again/.test(e.message || '')) setTimeout(() => $('#auth-2fa-back').click(), 1500); }
    };
    $('#auth-2fa-go').onclick = verify2;
    $('#auth-2fa-code').addEventListener('keydown', (e) => { if (e.key === 'Enter') verify2(); });
    $('#auth-2fa-code').addEventListener('input', (e) => { if (!backupMode && /^\d{6}$/.test(e.target.value)) verify2(); });
    // two-step in Settings
    $('#mfa-cur-go').onclick = async () => {
      const code = $('#mfa-cur').value;
      try {
        if (mfaMode === 'change') return mfaScan(code);
        if (mfaMode === 'backup') { showCodes((await call('mfa_backup', { token: tok(), code })).backup_codes); return refresh(); }
        if (mfaMode === 'off') { await call('mfa_disable', { token: tok(), code }); $('#mfa-dlg').close(); return refresh(); }
      } catch (e) { msg(e.message || String(e), false, '#mfa-msg'); }
    };
    $('#mfa-new-go').onclick = async () => {
      try { showCodes((await call('mfa_enable', { token: tok(), code: $('#mfa-new').value })).backup_codes); refresh(); }
      catch (e) { msg(e.message || String(e), false, '#mfa-msg'); }
    };
    $('#mfa-copy').onclick = () => navigator.clipboard && navigator.clipboard.writeText($('#mfa-key').textContent.replace(/ /g, ''));
    $('#mfa-codes-copy').onclick = () => navigator.clipboard && navigator.clipboard.writeText($('#mfa-codes').textContent);
    $('#mfa-codes-dl').onclick = () => {
      const a = document.createElement('a');
      a.href = URL.createObjectURL(new Blob(['Creator Pulse backup codes (each works once)\n\n' + $('#mfa-codes').textContent + '\n'], { type: 'text/plain' }));
      a.download = 'creator-pulse-backup-codes.txt'; a.click();
    };
    $('#mfa-done').onclick = () => $('#mfa-dlg').close();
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
      try { const r = await call('phone_verify', { number: phoneTo, code: $('#auth-code').value }); if (!r.need_2fa) $('#auth-phone').hidden = true; done(r); }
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
