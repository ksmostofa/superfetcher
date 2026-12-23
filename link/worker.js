// Passes encrypted pieces from the computer that shares to whoever has the link.
// Nothing is kept here, and the key is after the # of the link, which browsers never send.
//
//   GET  /ID              the page
//   GET  /host/ID         the sharing computer waits here for requests (WebSocket)
//   GET  /get/ID/WHAT     somebody wants a piece: "card" (what there is) or "FILE.PIECE"
//   POST /give/ID/N       the sharing computer answers request N
import page from './page.html';
import pull from './pull.txt';
import sw from './sw.txt';

const safe = { 'X-Content-Type-Options': 'nosniff', 'Referrer-Policy': 'no-referrer', 'X-Robots-Tag': 'noindex', 'X-Frame-Options': 'SAMEORIGIN' };
const file = (body, type) => new Response(body, { headers: { ...safe, 'Content-Type': type + '; charset=utf-8', 'Cache-Control': 'max-age=300',
  'Content-Security-Policy': "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; connect-src 'self'; worker-src 'self'; frame-src 'self'; base-uri 'none'; form-action 'none'" } });
const no = (code, why) => new Response(why, { status: code, headers: safe });

export default {
  fetch(r, env) {
    const { pathname } = new URL(r.url), [, op, id] = pathname.split('/');
    if (pathname === '/pull.js') return file(pull, 'text/javascript');
    if (pathname === '/sw.js') return file(sw, 'text/javascript');
    if (/^\/[\w-]{10}$/.test(pathname)) return file(page, 'text/html');
    if (!['host', 'get', 'give'].includes(op) || !/^[\w-]{10}$/.test(id || '')) return pathname === '/' ? Response.redirect('https://superfetcher.pages.dev/', 302) : no(404, 'Not here');
    return env.ROOMS.get(env.ROOMS.idFromName(id)).fetch(r);
  },
};

export class Room {
  constructor(state) {
    this.state = state;
    this.want = new Map();
    // Answered without waking the room, so a link that waits costs nothing.
    state.setWebSocketAutoResponse(new WebSocketRequestResponsePair('ping', 'pong'));
  }

  async fetch(r) {
    const [, op, , what] = new URL(r.url).pathname.split('/');
    if (op === 'host') {
      const own = r.headers.get('X-Own') || '';
      if (r.headers.get('Upgrade') !== 'websocket' || own.length < 20) return no(400, 'Not like this');
      const before = this.state.getWebSockets();
      if (before.some(w => w.deserializeAttachment() !== own)) return no(403, 'This link belongs to someone else');
      before.forEach(w => w.close(1000, 'You are here again'));
      const [theirs, ours] = Object.values(new WebSocketPair());
      this.state.acceptWebSocket(ours);
      ours.serializeAttachment(own);
      return new Response(null, { status: 101, webSocket: theirs });
    }
    if (op === 'get') {
      const host = this.state.getWebSockets().filter(w => w.readyState === 1).pop();
      if (!host || !/^(card|\d+\.\d+)$/.test(what)) return no(404, 'The computer that shares this is not there');
      const n = crypto.randomUUID();
      const answer = await new Promise(ok => {
        this.want.set(n, ok);
        setTimeout(ok, 30000);
        try { host.send(n + ' ' + what) } catch { ok() }
      });
      this.want.delete(n);
      if (!answer) return no(504, 'The computer that shares this did not answer');
      if (!answer.size) return no(410, 'This file is not there any more');
      return new Response(answer.body, { headers: { ...safe, 'Content-Type': 'application/octet-stream', 'Cache-Control': 'no-store' } });
    }
    const ok = this.want.get(what), size = +r.headers.get('Content-Length');
    if (r.method !== 'POST' || !ok) return no(410, 'Nobody waits for this any more');
    if (size > 9 << 20) return no(413, 'Too much at once');
    if (!size) return ok({ size }), no(200, 'Told them');
    // As fast as they take it, and not faster: nothing piles up here.
    const { readable, writable } = new FixedLengthStream(size);
    ok({ size, body: readable });
    try { await r.body.pipeTo(writable) } catch { return no(499, 'They left') }
    return no(200, 'They have it');
  }

  webSocketMessage() {}
  webSocketClose(w) { try { w.close() } catch {} }
}
