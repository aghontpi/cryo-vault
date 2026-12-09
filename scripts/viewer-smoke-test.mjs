import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { once } from "node:events";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

const [cli, viewer] = process.argv.slice(2).map((path) => resolve(path));
const directory = await mkdtemp(join(tmpdir(), "cryo-viewer-smoke-"));
const archive = join(directory, "db");
const imports = join(directory, "import");
const marker = "viewer smoke marker";
let processExit;
let server;
let lines;
let startupTimer;

try {
    await mkdir(archive);
    await mkdir(imports);
    await writeFile(join(imports, "session.json"), JSON.stringify({
        session_id: "viewer-smoke",
        messages: [{ role: "user", content: marker }],
    }));
    execFileSync(cli, ["--db", archive, "capture", "run", "--platform", "generic", "--settle", "0s"], {
        env: { ...process.env, CRYO_CAPTURE_IMPORT_ROOTS: imports },
        stdio: "inherit",
        timeout: 30_000,
    });

    server = spawn(viewer, ["--db", archive], { stdio: ["ignore", "pipe", "inherit"] });
    processExit = once(server, "exit");
    lines = createInterface({ input: server.stdout });
    const [line] = await Promise.race([
        once(lines, "line"),
        processExit.then(([code, signal]) => {
            throw new Error(`Viewer exited before listening (${code ?? signal})`);
        }),
        new Promise((_, reject) => {
            startupTimer = setTimeout(() => reject(new Error("Viewer startup timed out")), 10_000);
        }),
    ]);
    const url = new URL(line.replace(/^CryoVault viewer: /, ""));
    const page = await fetch(url.origin, { signal: AbortSignal.timeout(5_000) });
    assert.equal(page.status, 200);
    assert.match(await page.text(), /CryoVault/i);

    const endpoint = new URL("/api/sessions", url);
    endpoint.searchParams.set("q", marker);
    const sessions = await fetch(endpoint, {
        headers: { "X-Cryo-Token": url.hash.slice(1) },
        signal: AbortSignal.timeout(5_000),
    });
    assert.equal(sessions.status, 200);
    assert.equal((await sessions.json()).total, 1);
    console.log("Viewer served the browser page and found the captured test session.");
} finally {
    clearTimeout(startupTimer);
    lines?.close();
    if (server?.pid) {
        server.kill();
        await processExit;
    }
    await rm(directory, { recursive: true, force: true });
}
