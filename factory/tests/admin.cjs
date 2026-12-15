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
    input: args[0] === "capture" ? "sample" : undefined,
    timeout: 15000,
    env: { ...process.env, FLOWFIELD_UPDATE_CHECKS: "0" },
  });
  assert.equal(
    r.status,
    code,
    [args, r.stderr, r.stdout.slice(0, 360)].join(" "),
  );
  return JSON.parse(r.stdout);
}
async function exercise(browser) {
  const errors = [];
  let pages = 0;
  let changes = 0;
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
  first.on("request", (req) => {
    const path = new URL(req.url()).pathname;
    if (path === "/panel") pages++;
    if (path === "/changes") changes++;
    if (path === "/api")
      assert.notEqual(req.postDataJSON()?.action?.op, "overview");
  });
  const url = cli(["service", "start"]).url;
  await first.goto(url);
  await first.locator("#status.ok").waitFor();
  assert.equal(await first.getByRole("button", { name: "Refresh" }).count(), 0);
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
  const repo = join(home, "checkout");
  fs.mkdirSync(repo);
  const git = (...args) => {
    const proc = spawnSync(
      "git",
      [
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.org",
        "-c",
        "commit.gpgsign=false",
        ...args,
      ],
      { cwd: repo },
    );
    assert.equal(proc.status, 0, String(proc.stderr));
  };
  git("init", "-q");
  git("commit", "--allow-empty", "-qm", "Original");
  const { id, source } = cli(
    ["apply", "@notes", "--repo", repo, "--allow-local"],
    3,
  );
  await first.locator("td a").filter({ hasText: "Release notes" }).click();
  await first.getByRole("columnheader", { name: "Environment" }).waitFor();
  await first.getByRole("link", { name: "prepare", exact: true }).click();
  await first.getByRole("heading", { name: "Command" }).waitFor();
  assert.equal(first.url(), url + "runs/" + id + "/steps/prepare");
  await first.reload();
  await first.getByText("None", { exact: true }).first().waitFor();
  await first.locator("summary").filter({ hasText: "notes.txt" }).click();
  const [download] = await Promise.all([
    first.waitForEvent("download"),
    first.getByRole("button", { name: "Download", exact: true }).click(),
  ]);
  assert.equal(fs.readFileSync(await download.path(), "utf8"), "Release notes");
  await first.goBack();
  await first.locator("textarea").fill("Still reviewing");
  first.once("dialog", (dialog) => dialog.dismiss());
  await first.locator("#nav").getByText("Usage").click();
  assert.equal(first.url(), url + "runs/" + id);
  const dismissed = first
    .waitForEvent("dialog")
    .then((dialog) => dialog.dismiss());
  await first.goBack();
  await dismissed;
  await first.waitForURL(url + "runs/" + id);
  assert.equal(await first.locator("textarea").inputValue(), "Still reviewing");
  await first.locator("textarea").fill("");
  await first.goForward();
  await first.getByRole("heading", { name: "Command" }).waitFor();
  await first.goBack();
  await second.goto(cli(["dashboard", "--run", id]));
  await second.locator("textarea").fill("Looks good");
  assert.equal(second.url(), cli(["dashboard", "--run", id]));
  assert(await second.evaluate(() => document.body.scrollWidth <= innerWidth));
  git("commit", "--allow-empty", "-qm", "Update");
  for (const page of [first, second]) {
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await page
      .getByText("Reviewing " + source.slice(0, 8) + ".", { exact: false })
      .waitFor();
    assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth));
  }
  await second.getByText(/review changed/).waitFor();
  assert.equal(await second.locator("textarea").inputValue(), "Looks good");
  await second.getByRole("button", { name: "Use latest review" }).click();
  const connections = changes;
  cli(["service", "stop"]);
  await first.locator("#status.lost").waitFor();
  cli(["service", "start", "--port", new URL(url).port]);
  await first.locator("#status.ok").waitFor();
  await second.locator("#status.ok").waitFor({ state: "attached" });
  assert(changes > connections);
  assert.equal(await second.locator("textarea").inputValue(), "Looks good");
  await first.locator("textarea").fill("Check the date");
  await first.getByText("Hold", { exact: true }).click();
  await first.locator("#content p").getByText("Check the date").waitFor();
  await second.getByText(/review changed/).waitFor();
  assert(await second.getByRole("button", { name: "Approve" }).isDisabled());
  assert.equal(await second.locator("textarea").inputValue(), "Looks good");
  await second.getByRole("button", { name: "Use latest review" }).click();
  await second.locator("textarea").fill("Date confirmed");
  await second.getByRole("button", { name: "Approve" }).click();
  await second.locator("#accept").click();
  await second.getByText("Passed", { exact: true }).nth(3).waitFor();
  assert.equal(cli(["show", id]).state, "passed");
  await first.locator("#nav").getByText("Recipes").click();
  await first.locator("td a").filter({ hasText: "Release notes" }).click();
  await first.locator("td a").filter({ hasText: "prepare" }).click();
  await first.getByRole("heading", { name: "Command" }).waitFor();
  assert.match(first.url(), /\/recipes\/saved\/notes\/[0-9a-f]{12}\/steps\/prepare$/);
  await first.reload();
  await first.getByRole("heading", { name: "Command" }).waitFor();
  const names = Array.from(
    { length: 28 },
    (_, n) => "item-" + String(n).padStart(2, "0") + ".txt",
  );
  fs.writeFileSync(
    file,
    JSON.stringify({
      version: 1,
      title: "Many outputs",
      steps: [
        {
          id: "generate",
          command: ["touch", ...names],
          outputs: names,
        },
      ],
    }),
  );
  const many = cli(["apply", file, "--allow-local"]);
  await first.goto(cli(["dashboard", "--run", many.id]));
  const files = first.getByRole("group", { name: "Outputs pagination" });
  await files.getByText("1–25 of 28").waitFor();
  assert.equal(
    await first.locator("summary").filter({ hasText: "item-" }).count(),
    25,
  );
  await files.getByRole("button", { name: "Next page" }).click();
  await files.getByText("26–28 of 28").waitFor();
  await first
    .locator("summary")
    .filter({ hasText: names.at(-1) })
    .click();
  await first.getByText("Empty file", { exact: true }).waitFor();
  await first.goBack();
  await files.getByText("1–25 of 28").waitFor();
  await first.locator("#nav").getByText("Runs").click();
  for (let i = 0; i < 51; i++) cli(["capture", "message-" + i + ".txt"]);
  const runs = first.getByRole("group", { name: "Runs pagination" });
  await runs.getByText("1–25 of 53").waitFor();
  assert.equal(cli(["list", "--page", "2"]).length, 3);
  await runs.getByRole("button", { name: "Last page" }).click();
  await runs.getByText("51–53 of 53").waitFor();
  await first.reload();
  await runs.getByText("51–53 of 53").waitFor();
  await first.locator("td a").filter({ hasText: "Many outputs" }).click();
  await files.getByText("1–25 of 28").waitFor();
  await first.goBack();
  await runs.getByText("51–53 of 53").waitFor();
  await first.locator("#search").fill("message-1");
  await runs.getByText("1–11 of 11").waitFor();
  assert.equal(first.url(), url + "runs?q=message-1");
  const live = cli([
    "run",
    "--allow-local",
    "--detach",
    "--",
    "sh",
    "-c",
    "echo build-start; echo linting >&2; sleep 25",
  ]);
  await first.goto(url + "#view=runs&project=*&id=" + live.id + "&step=run");
  await first.waitForURL(url + "runs/" + live.id + "/steps/run");
  const output = first.locator(".live-output");
  await output.getByText("build-start").waitFor();
  await output.getByLabel("Log stream").selectOption("stderr");
  await output.getByText("linting").waitFor();
  await output.getByRole("button", { name: "Pause" }).click();
  await output.getByRole("button", { name: "Resume" }).click();
  cli(["stop", live.id]);
  await output.waitFor({ state: "hidden" });
  const png = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=",
    "base64",
  );
  const recording = await first.evaluate(async () => {
    const canvas = document.createElement("canvas");
    canvas.width = 320;
    canvas.height = 180;
    const context = canvas.getContext("2d");
    const stream = canvas.captureStream(12);
    const recorder = new MediaRecorder(stream, { mimeType: "video/webm" });
    const data = new Promise((resolve) => {
      recorder.ondataavailable = (e) => resolve(e.data);
    });
    recorder.start();
    for (const color of ["#448b77", "#882a46", "#f4ecd6"]) {
      context.fillStyle = color;
      context.fillRect(0, 0, 320, 180);
      await new Promise((resolve) => setTimeout(resolve, 120));
    }
    recorder.stop();
    const blob = await data;
    stream.getTracks().forEach((t) => t.stop());
    return Array.from(new Uint8Array(await blob.arrayBuffer()));
  });
  const samples = {
    "layout.webm": Buffer.from(recording),
    "report.md": [
      "# Release report",
      "![remote](https://example.invalid/track.png)",
      "<script>window.injected = true</script>",
      "## Changes",
      "Long report. ".repeat(850),
      "|File|State|\n|---|---|\n|bundle|Ready|",
    ].join("\n\n"),
    "metrics.csv": 'File,Bytes\n"file,one",12\n' + "bundle,32\n".repeat(52),
    "results.json": '{"success":true,"id":9007199254740993}',
    "before.png": png,
    "after.png": png,
    "clip.webm": "invalid media",
    "report.html": "<script>window.injected = true</script>",
  };
  for (const [name, value] of Object.entries(samples))
    fs.writeFileSync(join(repo, name), value);
  git("add", ".");
  git("commit", "-qm", "Reports");
  const capture = (outputs) => {
    fs.writeFileSync(
      file,
      JSON.stringify({
        version: 1,
        title: "Reports",
        steps: [{ id: "files", capture: true, outputs }],
      }),
    );
    return cli(["apply", file, "--repo", repo]).id;
  };
  const reports = capture(Object.keys(samples));
  const next = capture(["after.png"]);
  for (const p of [first, second]) {
    const external = [];
    p.on("request", (req) => {
      if (req.url().includes("example.invalid")) external.push(req.url());
    });
    const visit = (id) => p.goto(url + "runs/" + id);
    const expand = (name) =>
      p.locator("summary").filter({ hasText: name }).click();
    await visit(reports);
    await p.evaluate(() =>
      Object.defineProperty(navigator, "clipboard", {
        value: {
          writeText: async (text) => {
            window.copied = text;
          },
        },
      }),
    );
    await p.getByText("Copy run ID").click();
    assert.equal(await p.evaluate(() => window.copied), reports);
    await expand("report.md");
    await p.getByRole("heading", { name: "Release report" }).waitFor();
    await p.getByRole("cell", { name: "Ready" }).waitFor();
    const heading = p.locator(".report thead");
    assert.equal(
      await heading
        .locator("th")
        .first()
        .evaluate((el) => getComputedStyle(el).overflowWrap),
      "normal",
    );
    assert(
      await heading.evaluate(
        (el) =>
          el.offsetHeight > 10 && getComputedStyle(el).clipPath === "none",
      ),
    );
    assert.equal(await p.locator(".report img, .report script").count(), 0);
    const toolbar = p.locator(".file[open] .file-actions");
    assert.equal(
      (await toolbar.getByText("Show source").boundingBox()).y,
      (await toolbar.getByText("Download").boundingBox()).y,
    );
    await p.getByText("Show source").click();
    await p
      .locator(".file pre")
      .filter({ hasText: "# Release report" })
      .waitFor();
    await expand("report.md");
    await expand("report.html");
    await p.locator(".file pre").filter({ hasText: "<script>" }).waitFor();
    assert.equal(await p.evaluate(() => window.injected), undefined);
    assert.deepEqual(external, []);
    await expand("metrics.csv");
    await p.getByRole("cell", { name: "file,one" }).waitFor();
    await p.getByRole("button", { name: "Next", exact: true }).click();
    await p.getByText("Page 2 of 2").waitFor();
    assert.equal(await p.locator(".report tr").count(), 4);
    await expand("results.json");
    await p
      .locator(".file pre")
      .filter({ hasText: '"success": true' })
      .waitFor();
    await p
      .locator(".file pre")
      .filter({ hasText: "9007199254740993" })
      .waitFor();
    await expand("layout.webm");
    await p.waitForFunction(
      () => document.querySelector("video")?.videoWidth === 320,
    );
    assert(
      await p
        .locator("video")
        .evaluate((v) => v.clientWidth <= 320 && v.clientHeight <= 180),
    );
    await expand("layout.webm");
    await expand("clip.webm");
    await p.getByText("This browser can’t display the file.").waitFor();
    assert.equal(
      await p.getByText(/Image gallery|Source and identifiers/).count(),
      0,
    );
    await expand("before.png");
    const photo = p.locator("details.file").filter({ hasText: "before.png" });
    await photo.locator("img.evidence-image").waitFor();
    assert.equal(await photo.locator("code").count(), 0);
    const compare = photo.getByRole("button", { name: "Compare with…" });
    assert.equal(
      (await compare.boundingBox()).y,
      (await photo.getByText("Download").boundingBox()).y,
    );
    await compare.click();
    await p.getByText(/Open another image/).waitFor();
    await expand("after.png");
    await p.locator(".image-pair img").nth(1).waitFor();
    await p.getByText("End comparison").click();
    await p.locator(".image-pair").waitFor({ state: "detached" });
    await expand("before.png");
    await compare.click();
    await p.getByText(/Open another image/).waitFor();
    await visit(next);
    await p.getByText(/Open another image/).waitFor();
    await p
      .locator(".file")
      .filter({ hasText: "before.png" })
      .waitFor({ state: "detached" });
    await expand("after.png");
    await p.waitForFunction(() => {
      const imgs = Array.from(document.querySelectorAll(".image-pair img"));
      return imgs.length === 2 && imgs.every((img) => img.naturalWidth === 1);
    });
    assert.equal(
      await p.evaluate(() => {
        const el = document.querySelector("#pane");
        return el.scrollWidth <= el.clientWidth + 1;
      }),
      true,
    );
    await p.getByText("End comparison").click();
    await p.locator("img.evidence-image").waitFor();
    await p.reload();
    await p.locator("summary").first().waitFor();
    assert.equal(await p.getByText(/Open another image/).count(), 0);
  }
  assert(pages > 0);
  assert.deepEqual(errors, []);
  console.log(
    "Live updates, reconnect, draft safety, page navigation, file viewers, image comparison, downloads and decisions passed",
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
  console.error(e.stack);
  process.exitCode = 1;
});
