import http.server
import os


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(os.environ.get("COMMIT", "unknown").encode())


http.server.HTTPServer(("", 8080), Handler).serve_forever()
