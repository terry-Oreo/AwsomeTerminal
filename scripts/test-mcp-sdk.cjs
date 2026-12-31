// Run from the Rust interop test. Only its short-lived HTTP fixture accepts
// valid tool calls. The stdio check never forwards a call to the user's GUI.
const assert = require("node:assert/strict");
const { Client } = require("@modelcontextprotocol/sdk/client/index.js");
const { StdioClientTransport } = require("@modelcontextprotocol/sdk/client/stdio.js");
const { StreamableHTTPClientTransport } = require("@modelcontextprotocol/sdk/client/streamableHttp.js");

async function check(transport, fixture) {
  const client = new Client({ name: "oreoterm-interop", version: "1.0" });
  try {
    await client.connect(transport);
    assert.equal(client.getServerVersion().name, "oreoterm");
    await client.ping();
    const { tools } = await client.listTools();
    assert.deepEqual(tools.map(t => t.name), [
      "list_sessions", "read_terminal", "send_input",
      "focus_terminal", "list_commands", "run_command",
    ]);
    const call = (name, args) => client.callTool({ name, arguments: args });
    const invalid = await call("read_terminal", {
      session_id: "00000000-0000-0000-0000-000000000000", lines: 0,
    });
    assert.equal(invalid.isError, true);
    if (fixture === "restricted") {
      assert.deepEqual((await call("list_sessions", {})).structuredContent.sessions, []);
      assert.deepEqual((await call("list_commands", {})).structuredContent.commands, []);
      assert.equal((await call("read_terminal", {})).isError, true);
      assert.equal((await call("send_input", { text: "blocked" })).isError, true);
    } else if (fixture) {
      const commands = await call("list_commands", {});
      assert.ok(commands.structuredContent.commands.some(({ id }) => id === "split_right"));
      const list = await call("list_sessions", {});
      assert.deepEqual(list.structuredContent, JSON.parse(list.content[0].text));
      const [{ session_id, writable }] = list.structuredContent.sessions;
      assert.equal(writable, true);
      const snapshot = await call("read_terminal", { session_id });
      assert.equal(snapshot.structuredContent.text, "SDK fixture");
      const active = await call("read_terminal", {});
      assert.equal(active.structuredContent.text, "SDK fixture");
      const sent = await call("send_input", { text: "test" });
      assert.equal(sent.structuredContent.session_id, session_id);
      assert.equal(sent.structuredContent.queued, true);
    }
  } finally {
    await client.close();
  }
}

async function main() {
  await check(new StdioClientTransport({ command: process.argv[2], args: ["--mcp"] }), false);
  console.log("stdio OK");
  const url = new URL(process.env.OREOTERM_TEST_URL);
  assert.equal(url.hostname, "127.0.0.1");
  const headers = { Authorization: "Bearer " + process.env.OREOTERM_TEST_TOKEN };
  await check(new StreamableHTTPClientTransport(url, { requestInit: { headers } }), true);
  const limited = new URL(process.env.OREOTERM_LIMITED_URL);
  assert.equal(limited.hostname, "127.0.0.1");
  const auth = { Authorization: "Bearer " + process.env.OREOTERM_LIMITED_TOKEN };
  await check(new StreamableHTTPClientTransport(limited, { requestInit: { headers: auth } }), "restricted");
  console.log("Streamable HTTP OK (all and restricted)");
}

setTimeout(() => process.exit(1), 20000).unref();
main().catch(error => {
  console.error(error.message);
  process.exitCode = 1;
});
