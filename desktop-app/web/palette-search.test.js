import test from "node:test";
import assert from "node:assert/strict";

import { buildPaletteItems, resolvePaletteAction } from "./palette-search.js";

const savedHosts = [
  {
    id: "host-prod",
    name: "Production",
    command: "ssh root@10.0.0.8 -p 22022",
  },
  {
    id: "host-jump",
    name: "Jump",
    command: "ssh dev@10.144.20.18 -p 22022",
  },
];

const sessions = [
  {
    id: "session-prod",
    hostId: "host-prod",
    title: "Production",
    command: "ssh root@10.0.0.8 -p 22022",
    connected: true,
    active: false,
  },
  {
    id: "session-dev",
    hostId: null,
    title: "Scratch",
    command: "ssh dev@example.com",
    connected: true,
    active: true,
  },
];

test("buildPaletteItems includes open sessions and saved hosts in one result list", () => {
  const items = buildPaletteItems({
    query: "pro",
    savedHosts,
    sessions,
  });

  assert.deepEqual(
    items.map((item) => ({ type: item.type, title: item.title })),
    [
      { type: "session", title: "Production" },
      { type: "host", title: "Production" },
    ],
  );
});

test("buildPaletteItems returns all sessions before hosts when query is empty", () => {
  const items = buildPaletteItems({
    query: "",
    savedHosts,
    sessions,
  });

  assert.deepEqual(
    items.map((item) => item.type),
    ["session", "session", "host", "host"],
  );
});

test("resolvePaletteAction switches to an already-open host session instead of opening a duplicate", () => {
  const hostItem = buildPaletteItems({
    query: "production",
    savedHosts,
    sessions,
  }).find((item) => item.type === "host");

  assert.deepEqual(
    resolvePaletteAction({
      item: hostItem,
      sessions,
    }),
    {
      type: "switch",
      sessionId: "session-prod",
    },
  );
});

test("resolvePaletteAction opens a new session when no matching host session exists", () => {
  const hostItem = buildPaletteItems({
    query: "jump",
    savedHosts,
    sessions,
  }).find((item) => item.type === "host");

  assert.deepEqual(
    resolvePaletteAction({
      item: hostItem,
      sessions,
    }),
    {
      type: "connect",
      hostId: "host-jump",
      command: "ssh dev@10.144.20.18 -p 22022",
    },
  );
});

test("resolvePaletteAction switches directly when a session item is chosen", () => {
  const sessionItem = buildPaletteItems({
    query: "scratch",
    savedHosts,
    sessions,
  })[0];

  assert.deepEqual(
    resolvePaletteAction({
      item: sessionItem,
      sessions,
    }),
    {
      type: "switch",
      sessionId: "session-dev",
    },
  );
});
