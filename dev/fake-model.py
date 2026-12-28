"""A scripted OpenAI-compatible model on localhost, to test agent hooks without an account.

First it asks for a raw `git commit`, then for the cz-rs command, then it stops.
Everything the agent sends back as a tool result is printed.
"""
import http.server
import json
import sys

STEPS = [
    "git add calc.py && git commit -m 'fixed stuff'",
    "git add calc.py",
    "cz-rs commit --type fix --subject 'add instead of subtract'",
]


class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        results = [m for m in request["messages"] if m["role"] == "tool"]
        tools = {t["function"]["name"]: t["function"] for t in request.get("tools", [])}
        name = next((n for n in ("bash", "shell") if n in tools), None)
        if results:
            print("RESULT", json.dumps(results[-1]["content"])[:600], flush=True)
        if name and len(results) < len(STEPS):
            values = {"command": STEPS[len(results)]}
            for key in tools[name]["parameters"].get("required", []):
                values.setdefault(key, "test")
            print("CALL", values["command"], flush=True)
            call = {"name": name, "arguments": json.dumps(values)}
            calls = [{"index": 0, "id": f"call_{len(results)}", "type": "function", "function": call}]
            delta, reason = {"role": "assistant", "tool_calls": calls}, "tool_calls"
        else:
            delta, reason = {"role": "assistant", "content": "done"}, "stop"
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        usage = {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        for choice in ({"delta": delta, "finish_reason": None}, {"delta": {}, "finish_reason": reason}):
            chunk = {"id": "x", "object": "chat.completion.chunk", "created": 0, "model": "fake",
                     "choices": [{"index": 0, **choice}], "usage": usage}
            self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Model).serve_forever()
