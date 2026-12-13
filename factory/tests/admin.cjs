// Run with node tests/admin.cjs PATH_TO_FLOWFIELD after installing web's
// Playwright dependency and Chromium. Everything lives in a temporary home.
const { createRequire } = require("node:module");
const { resolve, join } = require("node:path");
const { chromium } = createRequire(
  resolve(__dirname, "../../web/package.json"),
)("@playwright/test");
const { spawnSync } = require("node:child_process");
const { tmpdir } = require("node:os");
const fs = require("node:fs");
const assert = require("node:assert/strict");
const bin = resolve(process.argv[2]);
const home = fs.mkdtempSync(join(tmpdir(), "flowfield-panel-"));
function cli(args, code = 0) {
  const r = spawnSync(bin, ["--home", home, "--json", ...args], {
    encoding: "utf8",
    timeout: 15000,
    env: { ...process.env, FLOWFIELD_UPDATE_CHECKS: "0" },
  });
  assert.equal(r.status, code, r.stderr);
  return JSON.parse(r.stdout);
}
async function exercise(browser) {
  const errors = [];
  const first = await browser.newPage({
    viewport: { width: 1180, height: 780 },
  });
  const second = await browser.newPage({
    viewport: { width: 320, height: 720 },
    colorScheme: "dark",
  });
  for (const p of [first, second]) {
    p.setDefaultTimeout(10000);
    p.on("pageerror", (e) => errors.push(e.message));
  }
  await first.goto(cli(["service", "start"]).url);
  await first
    .getByRole("link", { name: "Documentation" })
    .locator("svg")
    .waitFor();
  await first.reload();
  await first.getByText("No runs yet").waitFor();
  const file = join(home, "plan.json");
  fs.writeFileSync(
    file,
    JSON.stringify({
      version: 1,
      title: "Release notes",
      steps: [
        {
          id: "prepare",
          command: ["sh", "-c", "printf 'Release notes' > notes.txt"],
          outputs: ["notes.txt"],
        },
        { id: "review", needs: ["prepare"], question: "Keep these notes?" },
        { id: "finish", needs: ["review"], command: ["printf", "finished"] },
      ],
    }),
  );
  cli(["save", "notes", file]);
  const { id } = cli(["apply", "@notes", "--allow-local"], 3);
  await first.locator("td a").filter({ hasText: "Release notes" }).click();
  await first.getByRole("columnheader", { name: "Environment" }).waitFor();
  await first.getByRole("link", { name: "prepare", exact: true }).click();
  await first.getByRole("heading", { name: "Command" }).waitFor();
  await first.getByText("None", { exact: true }).first().waitFor();
  await first.locator("summary").filter({ hasText: "notes.txt" }).click();
  const [download] = await Promise.all([
    first.waitForEvent("download"),
    first.getByRole("button", { name: "Download", exact: true }).click(),
  ]);
  assert.equal(fs.readFileSync(await download.path(), "utf8"), "Release notes");
  await first.goBack();
  await second.goto(cli(["dashboard", "--run", id]));
  await second.locator("textarea").fill("Looks good");
  assert.equal(second.url(), cli(["dashboard", "--run", id]));
  assert(await second.evaluate(() => document.body.scrollWidth <= innerWidth));
  await first.locator("textarea").fill("Check the date");
  await first.getByText("Hold", { exact: true }).click();
  await first.locator("#content p").getByText("Check the date").waitFor();
  await second.getByRole("button", { name: "Approve" }).click();
  await second.locator("#accept").click();
  await second.getByText(/review changed/).waitFor();
  assert.equal(await second.locator("textarea").inputValue(), "Looks good");
  second.on("dialog", (d) => d.accept());
  await second.reload();
  await second.locator("textarea").fill("Date confirmed");
  await second.getByRole("button", { name: "Approve" }).click();
  await second.locator("#accept").click();
  await second.getByText("Passed", { exact: true }).nth(3).waitFor();
  assert.equal(cli(["show", id]).state, "passed");
  await first.locator("#nav").getByText("Recipes").click();
  await first.locator("td a").filter({ hasText: "Release notes" }).click();
  await first.locator("td a").filter({ hasText: "prepare" }).click();
  await first.getByRole("heading", { name: "Command" }).waitFor();
  assert.deepEqual(errors, []);
  console.log(
    "Live dashboard, step inspection, downloads and concurrent decisions passed",
  );
}
async function run() {
  let browser;
  try {
    browser = await chromium.launch({ headless: true });
    await exercise(browser);
  } finally {
    await browser?.close();
    cli(["service", "stop"]);
    fs.rmSync(home, { recursive: true, force: true });
  }
}
run().catch((e) => {
  console.error(e.message);
  process.exitCode = 1;
});
