#!/usr/bin/env python3
# @description Serve the current directory over HTTP
# @--port:int = 8000 - Port to listen on
# @--bind = 127.0.0.1 - Address to bind to
import argparse
import http.server
import socketserver

parser = argparse.ArgumentParser(description="serve a directory over HTTP")
parser.add_argument("--port", type=int, default=8000)
parser.add_argument("--bind", default="127.0.0.1")
args = parser.parse_args()

address = (args.bind, args.port)
print(f"serving http://{args.bind}:{args.port}/ (ctrl-c to stop)")
with socketserver.TCPServer(address, http.server.SimpleHTTPRequestHandler) as httpd:
    httpd.serve_forever()
