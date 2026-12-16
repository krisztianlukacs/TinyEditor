#!/usr/bin/env python3
"""Local preview server for the built site (www/site). Serves 404.html for
unknown paths and the right type for .webmanifest. Usage: devserver.py PORT"""
import functools
import http.server
import sys
from pathlib import Path

SITE = Path(__file__).resolve().parent.parent / "site"


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".webmanifest": "application/manifest+json"}

    site = SITE

    def send_error(self, code, message=None, explain=None):
        page = self.site / "404.html"
        if code == 404 and page.exists():
            body = page.read_bytes()
            self.send_response(404)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(body)
        else:
            super().send_error(code, message, explain)

    def log_message(self, *args):
        if "-q" not in sys.argv:
            super().log_message(*args)


def make_server(port: int, site: Path = SITE) -> http.server.ThreadingHTTPServer:
    handler_cls = type("SiteHandler", (Handler,), {"site": Path(site)})
    handler = functools.partial(handler_cls, directory=str(site))
    return http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)


if __name__ == "__main__":
    port = int(sys.argv[1])
    srv = make_server(port)
    print(f"Serving {SITE} on http://127.0.0.1:{port}/  (Ctrl+C to stop)")
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        print("\nstopped")
