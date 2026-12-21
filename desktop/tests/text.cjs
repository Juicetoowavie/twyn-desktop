const assert = require("node:assert/strict");
const vm = require("node:vm");
const fs = require("node:fs");
const context = {};
vm.runInNewContext(fs.readFileSync(require.resolve("../ui/activity.js"), "utf8"), context);
for (const mode of ["auto","unsafe"]) for (const verb of ["Ran","Starting"]) {
  const label = `${verb} without asking (${mode} mode): Run: df`;
  assert.equal(context.actionFor(label)[0], "command");
  const history = context.splitHistory(`› ${label}\n-h\n✓ OK\nDone`);
  assert.equal(history.text, "Done");
  assert.equal(history.lines.length, 2);
}
vm.runInNewContext(fs.readFileSync(require.resolve("../ui/text.js"), "utf8"), context);
for (const hud of [false,true]) {
  const reply=context.renderReply("  ## **Title**\n- **Bold** and _italic_\n- `--a`\n3. nice\n\n```sh\n**raw** <test>\n```\n[site](https://example.com)",hud);
  assert.ok(reply.includes("<b>Title</b>"));
  assert.ok(reply.includes("<b>Bold</b> and <i>italic</i>"));
  assert.ok(reply.includes("**raw** &lt;test&gt;"));
  assert.ok(reply.includes(hud?"<tt>--a</tt>":"<code>--a</code>"));
  assert.ok(reply.includes(hud?"•":"<ul>"));
  assert.ok(reply.includes(hud?"3.":'value="3"'));
  assert.ok(!context.renderReply("<img src=x onerror=bad>",hud).includes("<img"));
}
