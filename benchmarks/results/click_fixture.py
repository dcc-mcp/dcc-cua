"""Loopback-only six-pad target for measure_action_latency.py. No input synthesis."""

import argparse
from contextlib import ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import math
from pathlib import Path
import secrets
from threading import Lock
import time


PAGE = b"""<!doctype html>
<meta charset=utf-8><title>Six-pad click fixture</title>
<style>
body {margin:0; background:#18202a; font:24px system-ui; color:white}
header {height:18vh; display:flex; align-items:center; justify-content:space-around}
main {display:grid; grid-template-columns:repeat(3,1fr); grid-template-rows:repeat(2,35vh); gap:2vh; margin:0 3vw}
button {background:#334359; color:white; font:600 12vh system-ui; border:0; border-radius:12px}
button.active {background:#68e5bf; color:#132f32}
</style>
<header>Six-pad click fixture <output>Ready</output></header>
<main><button>1</button><button>2</button><button>3</button>
<button>4</button><button>5</button><button>6</button></main>
<script>
const out = document.querySelector('output');
let chain = Promise.resolve(), count = 0;
for (const type of ['pointerdown', 'click']) {
  document.addEventListener(type, event => {
    const button = event.target.closest('button');
    const pad = button ? Number(button.textContent) : 0;
    const body = JSON.stringify({type, pad, trusted:event.isTrusted, t_ms:event.timeStamp});
    if (type === 'click') {
      document.querySelector('.active')?.classList.remove('active');
      button?.classList.add('active');
      out.textContent = 'Clicks ' + (++count) + ' / Last ' + pad;
    }
    chain = chain.then(async () => {
      const response = await fetch(location.pathname, {
        method:'POST', headers:{'Content-Type':'application/json'}, body
      });
      if (!response.ok) throw Error('Event log unavailable');
    });
    chain.catch(() => { out.textContent = 'Event log unavailable'; });
  }, true);
}
</script>"""


def valid_event(event):
    return (type(event) is dict and set(event) == {"type", "pad", "trusted", "t_ms"}
            and event["type"] in ("pointerdown", "click")
            and type(event["pad"]) is int and 0 <= event["pad"] <= 6
            and type(event["trusted"]) is bool
            and type(event["t_ms"]) in (int, float)
            and 0 <= event["t_ms"] < 1e12 and math.isfinite(event["t_ms"]))


def serve(events: Path, seconds: int, url_file: Path | None = None):
    route = "/" + secrets.token_urlsafe(24)
    lock = Lock()
    log = None
    if events.exists():
        raise FileExistsError(events)

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass  # Keep the temporary URL out of the event log.

        def do_GET(self):
            if self.path != route or self.headers.get("Host") != host:
                return self.send_error(404)
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Referrer-Policy", "no-referrer")
            self.send_header("Content-Security-Policy", "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'")
            self.end_headers()
            self.wfile.write(PAGE)

        def do_POST(self):
            nonlocal log
            if (self.path != route or self.headers.get("Host") != host
                    or self.headers.get("Origin") != origin
                    or self.headers.get_content_type() != "application/json"):
                return self.send_error(403)
            try:
                size = int(self.headers.get("Content-Length", "0"))
                if not 0 < size <= 512:
                    return self.send_error(400)
                event = json.loads(self.rfile.read(size))
            except ValueError:
                return self.send_error(400)
            if not valid_event(event):
                return self.send_error(400)
            with lock:
                if log is None:
                    # The benchmark checks that the sink is fresh before dispatch.
                    log = resources.enter_context(events.open("x", encoding="utf-8"))
                if log.tell() >= 1_000_000:
                    return self.send_error(413)
                log.write(json.dumps(event) + "\n")
                log.flush()
            self.send_response(204)
            self.end_headers()

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        host = f"127.0.0.1:{server.server_port}"
        origin = f"http://{host}"
        server.timeout = 0.5
        with ExitStack() as resources:
            if url_file is None:
                print(origin + route, flush=True)
            else:
                with url_file.open("x", encoding="utf-8") as output:
                    output.write(origin + route)
            deadline = time.monotonic() + seconds
            while time.monotonic() < deadline:
                server.handle_request()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--events", type=Path, required=True)
    parser.add_argument("--url-file", type=Path)
    parser.add_argument("--seconds", type=int, default=600)
    args = parser.parse_args()
    if not 1 <= args.seconds <= 3600:
        parser.error("--seconds must be between 1 and 3600")
    serve(args.events, args.seconds, args.url_file)
