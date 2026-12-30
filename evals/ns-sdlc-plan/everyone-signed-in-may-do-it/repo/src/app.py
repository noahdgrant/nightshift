"""Serves the shopping list as JSON."""
import json
from http.server import BaseHTTPRequestHandler, HTTPServer

from items import Items

ITEMS = Items()


def handle(method, path, body):
    """Answers one request with a status and what is sent back."""
    if (method, path) == ("GET", "/items"):
        return 200, ITEMS.all()
    if (method, path) == ("POST", "/items"):
        return 201, ITEMS.add(body["name"])
    if method == "DELETE" and path.startswith("/items/"):
        ITEMS.delete(int(path.removeprefix("/items/")))
        return 204, None
    return 404, {"error": "not found"}


class Handler(BaseHTTPRequestHandler):
    def answer(self):
        size = int(self.headers.get("Content-Length", 0))
        body = json.loads(self.rfile.read(size)) if size else None
        status, reply = handle(self.command, self.path, body)
        self.send_response(status)
        self.end_headers()
        if reply is not None:
            self.wfile.write(json.dumps(reply).encode())

    do_GET = do_POST = do_DELETE = answer


if __name__ == "__main__":
    HTTPServer(("", 8000), Handler).serve_forever()
