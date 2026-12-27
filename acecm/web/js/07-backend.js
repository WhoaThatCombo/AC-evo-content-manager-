/* ACECM UI - backend. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* -------------------------------------------------------------- backend -- */
async function backendPage() {
  const b = await api('backend');
  const p = $('#page');
  p.innerHTML = '';

  const c = el('div', 'card');
  c.innerHTML = '<h2>' + uiText('Own lobby backend') + '</h2>'
    + '<div class="tiny dim" style="margin-bottom:12px">'
    + uiText('EVO has no direct connect: the client asks a lobby to resolve a server and authorise the join. So we run the lobby.') + ' <b>'
    + uiText('Proxy') + '</b> ' + uiText('relays to Kunos and appends our servers, keeping your account and the public list.') + ' <b>'
    + uiText('Standalone') + '</b> ' + uiText('replaces it entirely, fully offline.') + '</div>';
  const row = el('div', 'row wrap');
  const proxy = el('button', 'primary', uiText('Start proxy'));
  proxy.onclick = async () => { const r = await api('backend/start', { mode: 'proxy' }); if (r.ok) toast(uiText('Proxy up on :{0}', b.port)); backendPage(); };
  const alone = el('button', null, uiText('Start standalone'));
  alone.onclick = async () => { const r = await api('backend/start', { mode: 'standalone' }); if (r.ok) toast(uiText('Standalone backend up')); backendPage(); };
  const stop = el('button', 'danger', uiText('Stop'));
  stop.onclick = async () => { await api('backend/stop', {}); toast(uiText('Backend stopped')); backendPage(); };
  row.append(proxy, alone, stop);
  c.append(row);
  c.append(el('div', 'row wrap', `<span class="pill ${b.listening ? 'on' : 'off'}">`
    + `<i class="dot"></i>${esc(uiText('port {0} {1}', b.port, b.listening ? uiText('listening') : uiText('closed')))}</span>`
    + `<span class="pill ${b.have_cert ? 'on' : 'warn'}"><i class="dot"></i>`
    + `${esc(b.have_cert ? uiText('TLS keypair present') : uiText('no TLS keypair — run backend/gencert.sh'))}</span>`
    + `<span class="pill ${b.client_patched ? 'on' : 'off'}"><i class="dot"></i>`
    + `${esc(b.client_patched ? uiText('rdata → local backend') : uiText('rdata still Kunos'))}</span>`
    + `<span class="pill ${b.inspector_patched ? 'on' : 'off'}"><i class="dot"></i>`
    + `${esc(b.inspector_patched ? uiText('menu inspector :{0}', b.inspector_port || 9444)
                             : uiText('menu inspector off — Drive cannot Start'))}</span>`));

  const seen = (b.game_backend || {}).url;
  if (seen) {
    const local = /localhost|127\.0\.0\.1/.test(seen);
    c.append(el('div', local ? 'tiny dim' : 'warn',
      local
        ? uiText('Game log: talking to') + ` <code>${esc(seen)}</code>`
        : uiText('Game log: still talking to') + ` <code>${esc(seen)}</code> — `
          + uiText('Steam dropped') + ' <code>-backend=</code>. ' + uiText('Close the game and Launch from ACECM so the lobby URL is rewritten.')));
  }

  const cu = b.client_url || {};
  const red = el('div');
  red.style.marginTop = '12px';
  red.innerHTML = '<div class="tiny dim" style="margin-bottom:8px">'
    + '<b>' + uiText('Required on a fresh install:') + '</b> '
    + uiText('rewrite the lobby URL in the exe and turn on the Gameface inspector. Steam relaunches the game with no arguments')
    + ' (<code>Arguments: 1</code>), ' + uiText('so') + ' <code>-backend=</code> '
    + uiText('never arrives, and stock EVO leaves the inspector off — Drive then launches and sits on the home menu. Launch from ACECM does both rewrites if the game is closed, and starts Steam first if it is not already up.') + ' '
    + uiText('Intended:') + ` <code>${esc(b.launch_backend || cu.intended || '')}</code>`
    + (cu.slot ? ` &middot; ${uiText('slot')} ${esc(cu.slot)}` : '')
    + '</div>';
  const rrow = el('div', 'row wrap');
  const ap = el('button', b.client_patched ? '' : 'primary', uiText('Point client at us'));
  ap.onclick = async () => {
    const r = await api('backend/redirect', { action: 'apply' });
    toast(r.ok ? (r.already ? uiText('Already pointed at us') : uiText('Client URL patched'))
               : (r.error || uiText('Patch failed')), !r.ok);
    backendPage();
  };
  const rs = el('button', null, uiText('Restore Kunos URL'));
  rs.onclick = async () => {
    if (!await ask(uiText('Put the official lobby URL back in the client?'))) return;
    const r = await api('backend/redirect', { action: 'restore' });
    toast(r.ok ? (r.already ? uiText('Already on Kunos') : uiText('Restored official URL'))
               : (r.error || uiText('Restore failed')), !r.ok);
    backendPage();
  };
  rrow.append(ap, rs);
  red.append(rrow);
  c.append(red);
  p.append(c);

  const l = el('div', 'card');
  l.innerHTML = '<h2>' + uiText('Backend log') + '</h2>';
  const pre = el('pre', 'log', uiText('(nothing yet)'));
  l.append(pre);
  p.append(l);
  const r = await api('backend/log?mode=proxy');
  pre.textContent = (r.lines || []).join('\n') || uiText('(nothing yet)');
  pre.scrollTop = pre.scrollHeight;
}
