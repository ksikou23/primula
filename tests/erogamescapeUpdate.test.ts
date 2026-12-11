import assert from "node:assert/strict";
import test from "node:test";
import { beginThumbnailCacheRead, setThumbnailCacheTargets } from "../src/features/games/thumbnailRequests.ts";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((success, failure) => {
    resolve = success;
    reject = failure;
  });
  return { promise, resolve, reject };
}

const idle = { status: "idle", stage: "preparing", completed: 0, total: 0, generation: 0 };
const running = { status: "running", stage: "games", completed: 3, total: 10, generation: 1 };
const finished = { ...running, status: "failed" };

async function setup(name: string, invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>) {
  Object.assign(globalThis, { window: { __TAURI_INTERNALS__: { invoke } } });
  const service = await import(`../src/features/settings/general/erogamescapeUpdate.ts?${name}`);
  await service.refreshErogamescapeUpdateStatus();
  return service;
}

test("an earlier operation prevents update until it finishes and reports failure", async () => {
  const operation = deferred<void>();
  const calls: string[] = [];
  const service = await setup("pending", async (command) => {
    calls.push(command);
    return idle;
  });
  const tracked = service.trackErogamescapeOperation(() => operation.promise);
  void tracked.catch(() => {});
  service.startErogamescapeUpdate();
  assert.equal(service.getErogamescapeUpdateSnapshot().pending, 1);
  assert.equal(calls.includes("update_erogamescape"), false);
  operation.reject("failed");
  await tracked.catch(() => {});
  assert.equal(service.getErogamescapeUpdateSnapshot().pending, 0);
  assert.equal(service.getErogamescapeUpdateSnapshot().operationError, true);
});

test("an operation whose caller shows its failure finishes without the shared error", async () => {
  const service = await setup("unreported", async () => idle);
  await assert.rejects(service.trackErogamescapeOperation(() => Promise.reject("duplicate"), { reportFailure: false }));
  assert.equal(service.getErogamescapeUpdateSnapshot().pending, 0);
  assert.equal(service.getErogamescapeUpdateSnapshot().operationError, false);
});

test("backend status releases the modal even if the update response is lost", async () => {
  let status = idle;
  const update = deferred<void>();
  const service = await setup("lost-response", async (command) => {
    if (command === "update_erogamescape") return update.promise;
    return status;
  });
  service.startErogamescapeUpdate();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, true);
  status = running;
  await service.refreshErogamescapeUpdateStatus();
  assert.equal(service.getErogamescapeUpdateSnapshot().update.completed, 3);
  assert.equal(service.getErogamescapeUpdateSnapshot().update.status, "running");
  status = finished;
  await service.refreshErogamescapeUpdateStatus();
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, false);
  assert.equal(service.getErogamescapeUpdateSnapshot().update.status, "failed");
});

test("a failed start remains recoverable if its status lookup also fails", async () => {
  let failStatus = false;
  let status = idle;
  const service = await setup("start-error", async (command) => {
    if (command === "update_erogamescape") throw new Error("start failed");
    if (command === "resolve_erogamescape_update_start") {
      status = { ...idle, status: "failed", generation: 1 };
      return true;
    }
    if (failStatus) throw new Error("status failed");
    return status;
  });
  failStatus = true;
  service.startErogamescapeUpdate();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, true);
  assert.equal(service.getErogamescapeUpdateSnapshot().statusError, true);
  failStatus = false;
  await service.refreshErogamescapeUpdateStatus();
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, false);
  assert.equal(service.getErogamescapeUpdateSnapshot().startError, true);
});

test("a stale status request cannot hide a quickly completed update", async () => {
  const stale = deferred<typeof idle>();
  const update = deferred<void>();
  let calls = 0;
  const service = await setup("stale-status", async (command) => {
    if (command === "update_erogamescape") return update.promise;
    if (command === "resolve_erogamescape_update_start") return false;
    calls += 1;
    if (calls === 2) return stale.promise;
    return calls === 1 ? idle : finished;
  });
  service.startErogamescapeUpdate();
  update.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
  stale.resolve(idle);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(service.getErogamescapeUpdateSnapshot().update.status, "failed");
  assert.equal(service.getErogamescapeUpdateSnapshot().startError, false);
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, false);
});

test("a missing start is fenced after the timeout and reported as a start failure", async (context) => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  let status = idle;
  let fencedGeneration: unknown;
  const service = await setup("missing-start", async (command, args) => {
    if (command === "update_erogamescape") return new Promise(() => {});
    if (command === "resolve_erogamescape_update_start") {
      fencedGeneration = args?.generation;
      status = { ...idle, status: "failed", generation: 1 };
      return true;
    }
    return status;
  });
  service.startErogamescapeUpdate();
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, true);
  context.mock.timers.tick(10_000);
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.equal(fencedGeneration, 0);
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, false);
  assert.equal(service.getErogamescapeUpdateSnapshot().startError, true);
});

test("a timed-out start that reached the backend remains blocked while running", async (context) => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  let status = idle;
  const service = await setup("start-race", async (command) => {
    if (command === "update_erogamescape") return new Promise(() => {});
    if (command === "resolve_erogamescape_update_start") {
      status = running;
      return false;
    }
    return status;
  });
  service.startErogamescapeUpdate();
  await new Promise<void>((resolve) => setImmediate(resolve));
  context.mock.timers.tick(10_000);
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.equal(service.getErogamescapeUpdateSnapshot().update.status, "running");
  assert.equal(service.getErogamescapeUpdateSnapshot().startError, false);
  await assert.rejects(
    service.trackErogamescapeOperation(async () => {}),
    (error) => error === "update_in_progress",
  );
});

test("status polling recovers even if the start resolution response is lost", async (context) => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  let status = idle;
  const service = await setup("lost-recovery-response", async (command) => {
    if (command === "update_erogamescape") return new Promise(() => {});
    if (command === "resolve_erogamescape_update_start") {
      status = { ...idle, status: "failed", generation: 1 };
      return new Promise(() => {});
    }
    return status;
  });
  service.startErogamescapeUpdate();
  await new Promise<void>((resolve) => setImmediate(resolve));
  context.mock.timers.tick(10_000);
  await service.refreshErogamescapeUpdateStatus();
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, false);
  assert.equal(service.getErogamescapeUpdateSnapshot().update.status, "failed");
});

test("an unsupported platform can resolve a rejected start without changing status", async () => {
  const service = await setup("unsupported-start", async (command) => {
    if (command === "update_erogamescape") throw "unsupported_platform";
    if (command === "resolve_erogamescape_update_start") return true;
    return idle;
  });
  service.startErogamescapeUpdate();
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, false);
  assert.equal(service.getErogamescapeUpdateSnapshot().startError, true);
});

test("failed start recovery remains visible and can be retried", async (context) => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  let status = idle;
  let failRecovery = true;
  const service = await setup("recovery-retry", async (command) => {
    if (command === "update_erogamescape") return new Promise(() => {});
    if (command === "resolve_erogamescape_update_start") {
      if (failRecovery) throw new Error("recovery failed");
      status = { ...idle, status: "failed", generation: 1 };
      return true;
    }
    return status;
  });
  service.startErogamescapeUpdate();
  await new Promise<void>((resolve) => setImmediate(resolve));
  context.mock.timers.tick(10_000);
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.equal(service.getErogamescapeUpdateSnapshot().startTimeout, true);
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, true);
  failRecovery = false;
  await service.recoverErogamescapeUpdateStart();
  assert.equal(service.getErogamescapeUpdateSnapshot().starting, false);
  assert.equal(service.getErogamescapeUpdateSnapshot().startError, true);
});

test("a finished update invalidates frontend thumbnail cache even without events", async () => {
  let status = idle;
  const service = await setup("thumbnail-refresh", async (command) => {
    if (command === "get_erogamescape_update_status") return status;
    return null;
  });
  setThumbnailCacheTargets(["game"], []);
  const token = beginThumbnailCacheRead("game").token;
  status = finished;
  await service.refreshErogamescapeUpdateStatus();
  assert.notEqual(beginThumbnailCacheRead("game").token, token);
  setThumbnailCacheTargets([], []);
});

test("VNDB link warnings remain separate from operation errors", async () => {
  const service = await setup("vndb-link-warning", async () => idle);
  service.reportVndbLinkNotice("failed");
  assert.equal(service.getErogamescapeUpdateSnapshot().vndbLinkNotice, "failed");
  assert.equal(service.getErogamescapeUpdateSnapshot().operationError, false);
  service.dismissVndbLinkNotice();
  assert.equal(service.getErogamescapeUpdateSnapshot().vndbLinkNotice, null);
});

test("VNDB update failure is globally visible and stays dismissed until another failure", async () => {
  let status = idle;
  const service = await setup("vndb-update-warning", async () => status);
  status = { ...idle, generation: 1, status: "failed", stage: "vndb" };
  await service.refreshErogamescapeUpdateStatus();
  assert.equal(service.getErogamescapeUpdateSnapshot().vndbUpdateError, true);
  service.dismissVndbUpdateError();
  await service.refreshErogamescapeUpdateStatus();
  assert.equal(service.getErogamescapeUpdateSnapshot().vndbUpdateError, false);
  status = { ...status, generation: 2 };
  await service.refreshErogamescapeUpdateStatus();
  assert.equal(service.getErogamescapeUpdateSnapshot().vndbUpdateError, true);
});

test("an ErogameScape update failure is not reported as one of VNDB", async () => {
  let status: typeof idle & { erogamescapeFailed?: boolean } = idle;
  const service = await setup("erogamescape-update-failure", async () => status);
  status = { ...idle, generation: 1, status: "failed", stage: "vndb", erogamescapeFailed: true };
  await service.refreshErogamescapeUpdateStatus();
  assert.equal(service.getErogamescapeUpdateSnapshot().vndbUpdateError, false);
});

test("a stale wait status cannot leak into a later operation", async () => {
  const first = deferred<void>();
  const second = deferred<void>();
  const stale = deferred<typeof idle & { vndbWaiting: boolean }>();
  let calls = 0;
  const service = await setup("vndb-wait-stale", async () => {
    calls += 1;
    return calls === 1 ? idle : stale.promise;
  });
  const firstOperation = service.trackErogamescapeOperation(() => first.promise);
  const statusRequest = service.refreshErogamescapeUpdateStatus();
  first.resolve();
  await firstOperation;
  const secondOperation = service.trackErogamescapeOperation(() => second.promise);
  stale.resolve({ ...idle, vndbWaiting: true });
  await statusRequest;
  assert.equal(service.getErogamescapeUpdateSnapshot().update.vndbWaiting, false);
  second.resolve();
  await secondOperation;
});

test("wait status is cleared when an operation completes", async () => {
  const operation = deferred<void>();
  let waiting = false;
  const service = await setup("vndb-wait", async () => ({ ...idle, vndbWaiting: waiting }));
  const tracked = service.trackErogamescapeOperation(() => operation.promise);
  waiting = true;
  await service.refreshErogamescapeUpdateStatus();
  assert.equal(service.getErogamescapeUpdateSnapshot().update.vndbWaiting, true);
  operation.resolve();
  await tracked;
  assert.equal(service.getErogamescapeUpdateSnapshot().update.vndbWaiting, false);
});
