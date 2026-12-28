"""A scripted model on localhost, to test agent hooks without an account.

First it asks for a raw `git commit`, then for the cz-rs command, then it stops.
Everything the agent sends back as a tool result is printed.
It speaks the three protocols the agents use: OpenAI chat (opencode, pi), OpenAI responses (Codex)
and Anthropic messages (Claude Code).
"""
import http.server
import json
import sys

STEPS = [
    "git add calc.py && git commit -m 'fixed stuff'",
    "git add calc.py",
    "cz-rs commit --type fix --subject 'add instead of subtract'",
]
SHELLS = ("bash", "Bash", "shell", "shell_command", "exec_command")


def chat(request):
    results = [m["content"] for m in request["messages"] if m["role"] == "tool"]
    tools = {t["function"]["name"]: t["function"]["parameters"] for t in request.get("tools", [])}

    def reply(call):
        if call:
            name, values, number = call
            function = {"name": name, "arguments": json.dumps(values)}
            calls = [{"index": 0, "id": f"call_{number}", "type": "function", "function": function}]
            delta, reason = {"role": "assistant", "tool_calls": calls}, "tool_calls"
        else:
            delta, reason = {"role": "assistant", "content": "done"}, "stop"
        usage = {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        for choice in ({"delta": delta, "finish_reason": None}, {"delta": {}, "finish_reason": reason}):
            yield None, {"id": "x", "object": "chat.completion.chunk", "created": 0, "model": "fake",
                         "choices": [{"index": 0, **choice}], "usage": usage}

    return results, tools, reply


def responses(request):
    results = [i["output"] for i in request["input"] if i.get("type") == "function_call_output"]
    tools = {t["name"]: t["parameters"] for t in request.get("tools", []) if t["type"] == "function"}

    def reply(call):
        if call:
            name, values, number = call
            item = {"type": "function_call", "id": f"fc_{number}", "call_id": f"call_{number}",
                    "name": name, "arguments": json.dumps(values)}
        else:
            text = {"type": "output_text", "text": "done", "annotations": []}
            item = {"type": "message", "id": "msg", "role": "assistant", "content": [text]}
        usage = {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2}
        yield "response.created", {"response": {"id": "x"}}
        yield "response.output_item.done", {"output_index": 0, "item": item}
        yield "response.completed", {"response": {"id": "x", "output": [item], "usage": usage}}

    return results, tools, reply


def messages(request):
    blocks = [b for m in request["messages"] if isinstance(m["content"], list) for b in m["content"]]
    results = [b["content"] for b in blocks if b["type"] == "tool_result"]
    tools = {t["name"]: t["input_schema"] for t in request.get("tools", []) if "input_schema" in t}

    def reply(call):
        if call:
            name, values, number = call
            block = {"type": "tool_use", "id": f"toolu_{number}", "name": name, "input": {}}
            delta = {"type": "input_json_delta", "partial_json": json.dumps(values)}
        else:
            block, delta = {"type": "text", "text": ""}, {"type": "text_delta", "text": "done"}
        usage = {"input_tokens": 1, "output_tokens": 1}
        yield "message_start", {"message": {"id": "x", "type": "message", "role": "assistant", "content": [],
                                            "model": "fake", "stop_reason": None, "usage": usage}}
        yield "content_block_start", {"index": 0, "content_block": block}
        yield "content_block_delta", {"index": 0, "delta": delta}
        yield "content_block_stop", {"index": 0}
        yield "message_delta", {"delta": {"stop_reason": "tool_use" if call else "end_turn"}, "usage": usage}
        yield "message_stop", {}

    return results, tools, reply


PROTOCOLS = {"/v1/chat/completions": chat, "/v1/responses": responses, "/v1/messages": messages}


class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        protocol = PROTOCOLS.get(self.path.split("?")[0])
        if not protocol:
            print("UNKNOWN", self.path, flush=True)
            return self.send_error(404)
        results, tools, reply = protocol(request)
        name = next((n for n in SHELLS if n in tools), None)
        if results:
            print("RESULT", json.dumps(results[-1])[:600], flush=True)
        call = None
        if name and len(results) < len(STEPS):
            key = "cmd" if "cmd" in tools[name]["properties"] else "command"
            values = {key: STEPS[len(results)]}
            for other in tools[name].get("required", []):
                values.setdefault(other, "test")
            print("CALL", values[key], flush=True)
            call = name, values, len(results)
        elif not name:
            print("NO SHELL, tools:", *tools, flush=True)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for event, data in reply(call):
            if event:
                data = {"type": event, **data}
                self.wfile.write(f"event: {event}\n".encode())
            self.wfile.write(f"data: {json.dumps(data)}\n\n".encode())
        if protocol is chat:
            self.wfile.write(b"data: [DONE]\n\n")


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Model).serve_forever()
