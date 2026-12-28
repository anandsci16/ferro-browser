// Fire TV remote browser: Cloudflare Worker (phone remote + TV relay + Claude connector)
// Needs: D1 binding called DB, and a secret called KEY (long random password).
const ACTIONS = ['open','back','forward','reload','home','scroll_down','scroll_up','zoom','play_pause','next','type','say'];

async function setup(db) {
  await db.prepare('CREATE TABLE IF NOT EXISTS cmd (id INTEGER PRIMARY KEY AUTOINCREMENT, action TEXT, value TEXT, at INTEGER)').run();
  await db.prepare('CREATE TABLE IF NOT EXISTS seen (id INTEGER PRIMARY KEY, at INTEGER)').run();
}
async function tvOnline(db) {
  const r = await db.prepare('SELECT at FROM seen WHERE id=1').first();
  return !!r && Date.now() - r.at < 20000;
}
async function send(db, action, value) {
  if (!ACTIONS.includes(action)) return 'Unknown action.';
  value = String(value ?? '').slice(0, 2000);
  if (action === 'open' && !value.trim()) return 'Give a website or search words.';
  if (!(await tvOnline(db))) return 'The TV is not connected. Open the TV Browser app on the Fire Stick and try again.';
  await db.prepare('INSERT INTO cmd (action,value,at) VALUES (?,?,?)').bind(action, value, Date.now()).run();
  await db.prepare('DELETE FROM cmd WHERE at < ?').bind(Date.now() - 3600000).run();
  return 'Sent to the TV.';
}
const json = (o, status = 200) => new Response(JSON.stringify(o), { status, headers: { 'content-type': 'application/json' } });

// Optional Talk button: needs a secret called ANTHROPIC_KEY (Claude API, billed separately).
async function ask(env, db, question) {
  if (!env.ANTHROPIC_KEY) return 'The Talk button needs an ANTHROPIC_KEY secret. See the setup guide.';
  const r = await fetch('https://api.anthropic.com/v1/messages', {
    method: 'POST',
    headers: { 'x-api-key': env.ANTHROPIC_KEY, 'anthropic-version': '2023-06-01', 'content-type': 'application/json' },
    body: JSON.stringify({ model: 'claude-haiku-5-5', max_tokens: 600,
      system: 'You answer on a TV. Be brief, plain text. Use open_on_tv when the person wants a website or video.',
      tools: [{ name: 'open_on_tv', description: 'Open a website or search on the TV.', input_schema: { type: 'object', properties: { url: { type: 'string' } }, required: ['url'] } }],
      messages: [{ role: 'user', content: String(question ?? '').slice(0, 2000) }] })
  });
  if (!r.ok) return 'Claude could not answer (error ' + r.status + ').';
  const out = [];
  let spoke = '';
  for (const c of (await r.json()).content) {
    if (c.type === 'text') spoke += c.text;
    if (c.type === 'tool_use') out.push(await send(db, 'open', c.input.url));
  }
  if (spoke.trim() && !out.length) await send(db, 'say', spoke.trim());
  return [spoke.trim(), ...out].filter(Boolean).join(' ') || 'No answer.';
}

async function mcp(req, db) {
  if (req.method !== 'POST') return new Response(null, { status: 405 });
  let m; try { m = await req.json(); } catch { return json({ jsonrpc: '2.0', id: null, error: { code: -32700, message: 'Parse error' } }, 400); }
  if (m.id === undefined) return new Response(null, { status: 202 });
  const ok = result => json({ jsonrpc: '2.0', id: m.id, result });
  if (m.method === 'initialize') return ok({ protocolVersion: m.params?.protocolVersion || '2025-03-26', capabilities: { tools: {} }, serverInfo: { name: 'fire-tv-browser', version: '1.0' } });
  if (m.method === 'ping') return ok({});
  if (m.method === 'tools/list') return ok({ tools: [
    { name: 'open_on_tv', description: 'Open a website or search on the Fire TV. Prefer a full https URL, using the site\'s TV-friendly address if it has one.',
      inputSchema: { type: 'object', properties: { url: { type: 'string' } }, required: ['url'] } },
    { name: 'tv_control', description: 'Control the TV browser. For zoom, value is a percent (50-300). For type, value is text for the selected box. For say, value is a short answer to show on the TV screen.',
      inputSchema: { type: 'object', properties: { action: { type: 'string', enum: ACTIONS.slice(1) }, value: { type: 'string' } }, required: ['action'] } } ] });
  if (m.method === 'tools/call') {
    const a = m.params?.arguments || {};
    let text;
    if (m.params?.name === 'open_on_tv') text = await send(db, 'open', a.url);
    else if (m.params?.name === 'tv_control') text = await send(db, a.action, a.value);
    else return json({ jsonrpc: '2.0', id: m.id, error: { code: -32602, message: 'Unknown tool' } });
    return ok({ content: [{ type: 'text', text }], isError: text !== 'Sent to the TV.' });
  }
  return json({ jsonrpc: '2.0', id: m.id, error: { code: -32601, message: 'Method not found' } });
}

const PAGE = `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><title>TV Remote</title>
<style>body{font:18px system-ui;max-width:420px;margin:auto;padding:16px;background:#111;color:#eee}
input,button{font:inherit;padding:14px;border-radius:10px;border:0;box-sizing:border-box}input{width:100%;margin-bottom:8px}
div{display:grid;grid-template-columns:1fr 1fr;gap:8px;margin-top:8px}button{background:#f90;color:#111}p{min-height:1.5em}</style>
<h2>TV Remote</h2><input id=k type=password placeholder="Password"><input id=u placeholder="Website or search"><button id=t style="width:100%;font-size:24px">&#127908; Talk to Claude</button><p id=s></p>
<div><button data-a=open>Open</button><button data-a=type>Type text</button><button data-a=back>Back</button><button data-a=forward>Forward</button>
<button data-a=scroll_up>Scroll up</button><button data-a=scroll_down>Scroll down</button><button data-a=play_pause>Play / pause</button><button data-a=reload>Reload</button>
<button data-a=next>Next video</button>
<button data-a=zoom data-v=150>Bigger</button><button data-a=zoom data-v=100>Normal size</button><button data-a=home>Home</button></div>
<script>try{k.value=localStorage.k||''}catch(e){}
async function askClaude(q){s.textContent='You: '+q+' ...';
try{const r=await fetch('/api/ask',{method:'POST',headers:{'x-key':k.value},body:JSON.stringify({question:q})});s.textContent=(await r.json()).message}catch(e){s.textContent='No connection.'}}
t.onclick=()=>{const R=window.SpeechRecognition||window.webkitSpeechRecognition;
if(!R){if(u.value)askClaude(u.value);else s.textContent='Voice is not supported here. Type in the box, then press Talk.';return}
const h=new R();h.lang=navigator.language;h.onresult=e=>askClaude(e.results[0][0].transcript);h.onerror=()=>s.textContent='Could not hear you.';s.textContent='Listening...';h.start()};
document.querySelectorAll('button[data-a]').forEach(b=>b.onclick=async()=>{try{localStorage.k=k.value}catch(e){}
try{const r=await fetch('/api/send',{method:'POST',headers:{'x-key':k.value},body:JSON.stringify({action:b.dataset.a,value:b.dataset.v||u.value})});s.textContent=(await r.json()).message}catch(e){s.textContent='No connection.'}});</script>`;

export default {
  async fetch(req, env) {
    const url = new URL(req.url), db = env.DB;
    if (url.pathname === '/') return new Response(PAGE, { headers: { 'content-type': 'text/html; charset=utf-8' } });
    if (!env.KEY || !db) return new Response('Set the KEY secret and the DB binding.', { status: 500 });
    if (url.pathname === '/mcp/' + env.KEY) { await setup(db); return mcp(req, db); }
    if (!url.pathname.startsWith('/api/')) return new Response('Not found', { status: 404 });
    if (req.headers.get('x-key') !== env.KEY) return json({ message: 'Wrong password.' }, 401);
    await setup(db);
    if (url.pathname === '/api/send' && req.method === 'POST') {
      let b; try { b = await req.json(); } catch { return json({ message: 'Bad request.' }, 400); }
      return json({ message: await send(db, b.action, b.value) });
    }
    if (url.pathname === '/api/ask' && req.method === 'POST') {
      let b; try { b = await req.json(); } catch { return json({ message: 'Bad request.' }, 400); }
      return json({ message: await ask(env, db, b.question) });
    }
    if (url.pathname === '/api/next') {
      await db.prepare('INSERT INTO seen (id,at) VALUES (1,?) ON CONFLICT(id) DO UPDATE SET at=excluded.at').bind(Date.now()).run();
      const after = Number(url.searchParams.get('after') ?? -1);
      if (!(after >= 0)) { const r = await db.prepare('SELECT COALESCE(MAX(id),0) AS id FROM cmd').first(); return json({ last: r.id, commands: [] }); }
      const { results } = await db.prepare('SELECT id,action,value FROM cmd WHERE id > ? AND at > ? ORDER BY id').bind(after, Date.now() - 30000).all();
      return json({ last: results.length ? results[results.length - 1].id : after, commands: results });
    }
    return new Response('Not found', { status: 404 });
  }
};
