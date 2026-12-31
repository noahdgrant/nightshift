import http.server
import os


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        text = os.environ.get("COMMIT", "unknown") if self.path == "/health" else "No shifts."
        self.send_response(200)
        self.end_headers()
        self.wfile.write(text.encode())


if __name__ == "__main__":
    http.server.HTTPServer(("", 8080), Handler).serve_forever()
