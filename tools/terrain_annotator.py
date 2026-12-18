#!/usr/bin/env python3
"""terrain_annotator.py — browser GUI for transcribing Pebble terrain observations.

Tk isn't compiled into the NixOS Python, so this serves a single-page canvas
app from the standard library. Nothing leaves the machine: the server binds
127.0.0.1 and only reads/writes `terrain_data/worlds/`.

Workflow: pick a world, upload a screenshot of the official client, calibrate
two screen points against known world coordinates, then click terrain to
append `columns.csv` / `cells.csv` rows. Everything stays hand-editable text
(see `tools/terrain_text.py`).

Usage:
    python3 tools/terrain_annotator.py [--port 8765] [--no-browser]
"""

import argparse
import base64
import json
import mimetypes
import os
import re
import sys
import urllib.parse
import webbrowser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import terrain_text as tt  # noqa: E402

PAGE = r"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Pebble terrain annotator</title>
<style>
  :root { --bg:#17181c; --panel:#1f2127; --line:#33363f; --fg:#e7e8ea;
          --dim:#9aa0ab; --accent:#e8b93c; --ok:#69c46a; --bad:#e06c75; }
  * { box-sizing:border-box; }
  html, body { margin:0; height:100%; background:var(--bg); color:var(--fg);
               font:13px/1.4 system-ui, sans-serif; overflow:hidden; }
  #app { display:flex; height:100%; }
  #left { flex:1; position:relative; min-width:0; }
  canvas { display:block; width:100%; height:100%; cursor:crosshair; }
  #hud { position:absolute; left:8px; bottom:8px; background:#000a;
         padding:4px 8px; border-radius:4px; font:12px monospace; white-space:pre; }
  #side { width:340px; background:var(--panel); border-left:1px solid var(--line);
          overflow-y:auto; padding:10px; display:flex; flex-direction:column; gap:10px; }
  h3 { margin:0 0 4px; font-size:11px; text-transform:uppercase; color:var(--dim);
       letter-spacing:.08em; }
  .row { display:flex; gap:6px; align-items:center; }
  .row > * { flex:1; min-width:0; }
  button, select, input { background:#2a2d35; color:var(--fg); border:1px solid var(--line);
          border-radius:4px; padding:4px 8px; font:inherit; }
  button:hover { border-color:var(--accent); }
  button.on { background:#3a3216; border-color:var(--accent); color:var(--accent); }
  button:disabled { opacity:.45; }
  .modes { display:grid; grid-template-columns:1fr 1fr; gap:6px; }
  input[type=number] { width:70px; }
  label { color:var(--dim); }
  #log { font:11px monospace; color:var(--dim); white-space:pre-wrap; min-height:1em; }
  .chip { display:inline-block; padding:0 6px; border-radius:8px; background:#2a2d35;
          margin:2px 2px 0 0; font-size:11px; }
  #edits { max-height:180px; overflow-y:auto; font:11px monospace; color:var(--dim); }
  #edits div { padding:1px 0; border-bottom:1px solid #24262c; }
  .hint { color:var(--dim); font-size:11px; }
</style>
</head>
<body>
<div id="app">
  <div id="left">
    <canvas id="cv"></canvas>
    <div id="hud">no image</div>
  </div>
  <div id="side">
    <div>
      <h3>World</h3>
      <div class="row"><select id="worlds"></select><button id="newWorld" title="create world">＋</button></div>
      <div class="row" style="margin-top:4px">
        <label>seed</label><input id="seed" type="text" style="flex:3" placeholder="u64 or empty">
        <label>terrain</label><input id="terrain" type="number" min="0" style="flex:0 0 62px">
      </div>
    </div>
    <div>
      <h3>Shot</h3>
      <div class="row"><select id="shots"></select><button id="uploadBtn" title="add screenshot">＋</button></div>
      <input id="upload" type="file" accept="image/*" hidden>
      <div class="row" style="margin-top:4px">
        <label>overlay</label><input id="overlayFile" type="file" accept="image/*">
      </div>
      <div class="row"><label>opacity</label><input id="overlayAlpha" type="range" min="0" max="100" value="50"></div>
    </div>
    <div>
      <h3>Mode</h3>
      <div class="modes">
        <button id="mCal">1 · calibrate</button>
        <button id="mHeight" class="on">2 · height</button>
        <button id="mBlock">3 · block</button>
        <button id="mPan">4 · pan</button>
      </div>
      <div class="row" style="margin-top:6px">
        <label>plane</label>
        <select id="plane"><option value="top">top (x,z)</option><option value="side">side (x,y)</option></select>
        <label title="z coordinate for side views">z</label><input id="zFixed" type="number" value="0">
      </div>
      <div class="row" style="margin-top:4px">
        <label>height</label><input id="heightVal" type="number" value="64">
        <label>conf</label>
        <select id="conf"><option>approx</option><option>exact</option><option>guess</option></select>
      </div>
      <div class="row" style="margin-top:4px">
        <label>block</label>
        <select id="palette"></select>
      </div>
    </div>
    <div>
      <h3>Calibration</h3>
      <div class="row"><button id="calA">set point A</button><button id="calB">set point B</button></div>
      <div id="calState" class="hint">uncalibrated</div>
    </div>
    <div>
      <h3>Edits</h3>
      <div id="counts" class="hint">0 columns, 0 cells</div>
      <div class="row"><button id="undo">undo</button><button id="save">save (Ctrl+S)</button></div>
      <div id="edits"></div>
    </div>
    <div id="log"></div>
    <div class="hint">1–4 modes · wheel zoom · middle-drag or mode 4 pans ·
      right-click deletes · Ctrl+Z undo · side view: click a terrain top face.</div>
  </div>
</div>
<script>
"use strict";
const $ = (id) => document.getElementById(id);
const cv = $("cv"), ctx = cv.getContext("2d");
const state = {
  world: null, meta: {}, shots: [], shot: null,
  img: null, overlay: null, overlayAlpha: 0.5,
  scale: 1, ox: 0, oy: 0,
  plane: "top", zFixed: 0, heightVal: 64, conf: "approx",
  mode: "height", cal: null, calPts: [], pendingCal: null,
  colEdits: new Map(), cellEdits: new Map(), undo: [],
  deletedCols: new Set(), deletedCells: new Set(),
  dirty: false, hover: null,
};
const pad = (n, w) => String(n).padStart(w, "0");

function log(msg) { $("log").textContent = msg; }

async function api(path, opts) {
  const res = await fetch(path, opts);
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(data.error || res.statusText);
  return data;
}

/* ---------- world / shot management ---------- */

async function loadWorlds(selectName) {
  const { worlds } = await api("/api/worlds");
  if (!worlds.length) { await api("/api/world_new", post({ name: "qwen-home" })); }
  const list = worlds.length ? worlds : ["qwen-home"];
  $("worlds").innerHTML = list.map(w => `<option>${w}</option>`).join("");
  if (selectName) $("worlds").value = selectName;
  await loadWorld($("worlds").value);
}

async function loadWorld(name) {
  const data = await api("/api/world?name=" + encodeURIComponent(name));
  state.world = name;
  state.meta = data.meta || {};
  state.shots = data.shots || [];
  state.colEdits.clear(); state.cellEdits.clear(); state.undo = [];
  state.deletedCols = new Set(); state.deletedCells = new Set();
  $("plane").value = state.plane = "top";
  for (const r of data.columns || []) state.colEdits.set(r.x + "," + r.z, r);
  for (const r of data.cells || []) state.cellEdits.set(r.x + "," + r.y + "," + r.z, r);
  $("seed").value = state.meta.seed == null ? "" : state.meta.seed;
  $("terrain").value = state.meta.terrain == null ? "" : state.meta.terrain;
  $("shots").innerHTML = state.shots.map(s => `<option>${s}</option>`).join("") ||
                         `<option value="">(no shots)</option>`;
  if (state.shots.length) await loadShot(state.shots[state.shots.length - 1]);
  else { state.img = null; draw(); }
  refreshEdits();
}

async function loadShot(shot) {
  state.shot = shot;
  state.cal = null; state.calPts = [];
  state.img = await new Promise((ok, bad) => {
    const im = new Image();
    im.onload = () => ok(im);
    im.onerror = () => bad(new Error("image failed: " + shot));
    im.src = "/shots/" + encodeURIComponent(state.world) + "/" + encodeURIComponent(shot) + "?t=" + Date.now();
  });
  state.scale = Math.min(cv.width / state.img.width, cv.height / state.img.height, 4);
  state.ox = (cv.width - state.img.width * state.scale) / 2;
  state.oy = (cv.height - state.img.height * state.scale) / 2;
  const cal = await api("/api/cal?world=" + encodeURIComponent(state.world) +
                        "&shot=" + encodeURIComponent(shot)).catch(() => ({}));
  if (cal.cal) { state.cal = cal.cal; state.plane = cal.cal.plane || "top";
                 state.zFixed = cal.cal.zFixed || 0; updCalState(); }
  $("plane").value = state.plane;
  $("zFixed").value = state.zFixed;
  updCalState();
  draw();
}

function post(body) {
  return { method: "POST", headers: { "Content-Type": "application/json" },
           body: JSON.stringify(body) };
}

/* ---------- coordinate math ---------- */

function toImg(ev) {
  const r = cv.getBoundingClientRect();
  return { ix: (ev.clientX - r.left - state.ox) / state.scale,
           iy: (ev.clientY - r.top - state.oy) / state.scale };
}
function imgToWorld(ix, iy) {
  const c = state.cal;
  if (!c) return null;
  if (state.plane === "top") return { x: c.a * ix + c.b, z: c.c * iy + c.d };
  return { x: c.a * ix + c.b, y: c.c * iy + c.d };
}
function worldToImg(x, y2) {
  const c = state.cal;
  if (!c) return null;
  return { ix: (x - c.b) / c.a, iy: (y2 - c.d) / c.c };
}
function canvasPos(ix, iy) {
  return { cx: ix * state.scale + state.ox, cy: iy * state.scale + state.oy };
}

/* ---------- rendering ---------- */

function draw() {
  const w = cv.width, h = cv.height;
  ctx.fillStyle = "#101114"; ctx.fillRect(0, 0, w, h);
  if (!state.img) { $("hud").textContent = "no image"; return; }
  ctx.imageSmoothingEnabled = state.scale < 2;
  ctx.drawImage(state.img, state.ox, state.oy,
                state.img.width * state.scale, state.img.height * state.scale);
  if (state.overlay) {
    ctx.globalAlpha = state.overlayAlpha;
    ctx.drawImage(state.overlay, state.ox, state.oy,
                  state.overlay.width * state.scale, state.overlay.height * state.scale);
    ctx.globalAlpha = 1;
  }
  drawGrid();
  drawMarkers();
  const hv = state.hover;
  $("hud").textContent = state.shot
    ? `${state.shot}  ${state.scale.toFixed(2)}×\n` +
      (hv ? (state.plane === "top"
        ? `x ${Math.round(hv.x)}  z ${Math.round(hv.z)}`
        : `x ${Math.round(hv.x)}  y ${Math.round(hv.y)}  z ${state.zFixed}`)
        : "") +
      (state.cal ? "" : "\nuncalibrated — set points A and B")
    : "no image";
}

function drawGrid() {
  if (!state.cal || state.plane !== "top" || state.scale < 5 || !state.img) return;
  ctx.strokeStyle = "#ffffff22"; ctx.lineWidth = 1; ctx.beginPath();
  const step = state.scale < 12 ? 8 : 1;
  const tl = toImg({ clientX: 0, clientY: 0 });
  const br = toImg({ clientX: cv.width, clientY: cv.height });
  for (let x = Math.ceil((tl.ix - state.cal.b) / state.cal.a / step) * step;
       x <= (br.ix - state.cal.b) / state.cal.a; x += step) {
    const { cx } = canvasPos(x * state.cal.a + state.cal.b, 0);
    ctx.moveTo(cx, 0); ctx.lineTo(cx, cv.height);
  }
  for (let z = Math.ceil((tl.iy - state.cal.d) / state.cal.c / step) * step;
       z <= (br.iy - state.cal.d) / state.cal.c; z += step) {
    const { cy } = canvasPos(0, z * state.cal.c + state.cal.d);
    ctx.moveTo(0, cy); ctx.lineTo(cv.width, cy);
  }
  ctx.stroke();
}

function drawMarkers() {
  if (!state.cal) return;
  for (const r of state.colEdits.values()) {
    let p;
    if (state.plane === "top") p = worldToImg(r.x, r.z);
    else if (r.height != null && r.z === state.zFixed) p = worldToImg(r.x, r.height);
    if (!p) continue;
    const { cx, cy } = canvasPos(p.ix, p.iy);
    if (cx < -20 || cy < -20 || cx > cv.width + 20 || cy > cv.height + 20) continue;
    ctx.fillStyle = "#e8b93c"; ctx.globalAlpha = 0.75;
    ctx.fillRect(cx - 2, cy - 2, 4, 4); ctx.globalAlpha = 1;
    if (state.scale > 6) {
      ctx.fillStyle = "#ffe9a8"; ctx.font = "10px monospace";
      ctx.fillText(r.height, cx + 4, cy + 3);
    }
  }
  for (const r of state.cellEdits.values()) {
    let p;
    if (state.plane === "top") p = worldToImg(r.x, r.z);
    else if (r.z === state.zFixed) p = worldToImg(r.x, r.y);
    if (!p) continue;
    const { cx, cy } = canvasPos(p.ix, p.iy);
    ctx.strokeStyle = "#69c46a"; ctx.strokeRect(cx - 2, cy - 2, 4, 4);
  }
}

/* ---------- editing ---------- */

function setColumn(x, z, height, stateVal) {
  const key = x + "," + z;
  const prev = state.colEdits.get(key) || null;
  state.undo.push({ map: "col", key, prev });
  const row = Object.assign({}, prev || { x, z, height: null, state: null,
                                          conf: state.conf, note: state.shot });
  if (height !== undefined) row.height = height;
  if (stateVal !== undefined) row.state = stateVal;
  row.conf = state.conf;
  row.note = state.shot || "";
  state.colEdits.set(key, row);
  state.dirty = true;
  refreshEdits();
}

function setCell(x, y, z, stateVal) {
  const key = x + "," + y + "," + z;
  const prev = state.cellEdits.get(key) || null;
  state.undo.push({ map: "cell", key, prev });
  state.cellEdits.set(key, { x, y, z, state: stateVal,
                             conf: state.conf, note: state.shot || "" });
  state.dirty = true;
  refreshEdits();
}

function deleteAt(ev) {
  if (!state.cal) return;
  const { ix, iy } = toImg(ev);
  const w = imgToWorld(ix, iy);
  if (!w) return;
  if (state.plane === "top") {
    if (state.mode === "block") {
      const key = Math.round(w.x) + "," + Math.round(w.z);
      if (state.colEdits.has(key)) {
        state.undo.push({ map: "col", key, prev: state.colEdits.get(key) });
        const row = Object.assign({}, state.colEdits.get(key), { state: null });
        state.colEdits.set(key, row);
        state.dirty = true; refreshEdits();
      }
    } else {
      const key = Math.round(w.x) + "," + Math.round(w.z);
      if (state.colEdits.has(key)) {
        state.undo.push({ map: "col", key, prev: state.colEdits.get(key), del: true });
        state.colEdits.delete(key);
        state.deletedCols.add(key);
        state.dirty = true; refreshEdits();
      }
    }
  } else {
    const key = Math.round(w.x) + "," + Math.round(w.y) + "," + Number(state.zFixed);
    if (state.cellEdits.has(key)) {
      state.undo.push({ map: "cell", key, prev: state.cellEdits.get(key), del: true });
      state.cellEdits.delete(key);
      state.deletedCells.add(key);
      state.dirty = true; refreshEdits();
    }
  }
}

function applyClick(ev) {
  if (!state.cal) { log("calibrate first"); return; }
  const { ix, iy } = toImg(ev);
  const w = imgToWorld(ix, iy);
  if (!w) return;
  const x = Math.round(w.x);
  if (state.plane === "top") {
    const z = Math.round(w.z);
    if (state.mode === "height") setColumn(x, z, state.heightVal, undefined);
    else if (state.mode === "block") setColumn(x, z, undefined, paletteState());
  } else {
    const y = Math.round(w.y);
    const zFixed = Number(state.zFixed) || 0;
    if (state.mode === "height") setColumn(x, zFixed, y, undefined);
    else if (state.mode === "block") setCell(x, y, zFixed, paletteState());
  }
  draw();
}

function paletteState() {
  const name = $("palette").value;
  const entry = PALETTE[name];
  return entry ? entry[0] : 0;
}

async function undoLast() {
  const step = state.undo.pop();
  if (!step) return;
  const map = step.map === "col" ? state.colEdits : state.cellEdits;
  const delSet = step.map === "col" ? state.deletedCols : state.deletedCells;
  if (step.prev === null) map.delete(step.key);
  else map.set(step.key, step.prev);
  if (step.del) delSet.delete(step.key);
  state.dirty = true; refreshEdits(); draw();
}

function refreshEdits() {
  $("counts").textContent =
    `${state.colEdits.size} columns, ${state.cellEdits.size} cells`;
  const rows = [];
  for (const r of state.colEdits.values()) rows.push(`col (${r.x},${r.z}) h=${r.height ?? "-"} s=${r.state ?? "-"}`);
  for (const r of state.cellEdits.values()) rows.push(`cell (${r.x},${r.y},${r.z}) s=${r.state}`);
  $("edits").innerHTML = rows.slice(-200).map(t => `<div>${t}</div>`).join("");
  $("save").classList.toggle("on", state.dirty);
}

async function save() {
  // The seed is a u64: it must cross the API as a string (JS Numbers lose
  // precision above 2^53). The server converts it back to an int.
  const meta = { seed: $("seed").value.trim() || null,
                 terrain: $("terrain").value ? Number($("terrain").value) : null };
  try {
    const res = await api("/api/save", post({
      world: state.world, meta,
      columns: [...state.colEdits.values()],
      cells: [...state.cellEdits.values()],
      deleted_columns: [...state.deletedCols],
      deleted_cells: [...state.deletedCells],
    }));
    state.dirty = false;
    state.deletedCols.clear(); state.deletedCells.clear();
    refreshEdits();
    log(`saved ${res.columns} columns, ${res.cells} cells`);
  } catch (err) { log("save failed: " + err.message); }
}

/* ---------- calibration ---------- */

function updCalState() {
  const c = state.cal;
  $("calState").textContent = c
    ? `calibrated ${state.plane}: x=${c.a.toFixed(4)}·ix+${c.b.toFixed(2)}, ` +
      (state.plane === "top"
        ? `z=${c.c.toFixed(4)}·iy+${c.d.toFixed(2)}`
        : `y=${c.c.toFixed(4)}·iy+${c.d.toFixed(2)}`)
    : "uncalibrated";
}

async function setPoint(which, ev) {
  const { ix, iy } = toImg(ev);
  const promptText = state.plane === "top"
    ? "world x,z of this point (e.g. 120,45)"
    : "world x,y of this point (the block top, e.g. 120,64)";
  const raw = window.prompt(promptText);
  if (!raw) return;
  const parts = raw.split(",").map(s => Number(s.trim()));
  if (parts.length !== 2 || parts.some(isNaN)) { log("need two numbers"); return; }
  state.calPts = state.calPts.filter(p => p.which !== which);
  state.calPts.push({ which, ix, iy, w1: parts[0], w2: parts[1] });
  const a = state.calPts.find(p => p.which === "A");
  const b = state.calPts.find(p => p.which === "B");
  if (!a || !b) { log(`clicked ${which}; set the other point`); return; }
  if (Math.abs(b.ix - a.ix) < 4 || Math.abs(b.iy - a.iy) < 4) {
    log("points too close — pick two diagonal corners"); return;
  }
  const cA = (b.w1 - a.w1) / (b.ix - a.ix);
  const cB = a.w1 - cA * a.ix;
  const cC = (b.w2 - a.w2) / (b.iy - a.iy);
  const cD = a.w2 - cC * a.iy;
  state.cal = { plane: state.plane, a: cA, b: cB, c: cC, d: cD,
                zFixed: state.zFixed,
                points: state.calPts.map(p => ({ which: p.which, ix: p.ix, iy: p.iy,
                                                 w1: p.w1, w2: p.w2 })) };
  updCalState(); draw();
  await api("/api/cal", post({ world: state.world, shot: state.shot,
                               cal: state.cal })).catch(e => log("cal save failed: " + e.message));
}

/* ---------- input ---------- */

let drag = null;

cv.addEventListener("wheel", (ev) => {
  ev.preventDefault();
  const r = cv.getBoundingClientRect();
  const mx = ev.clientX - r.left, my = ev.clientY - r.top;
  const ix = (mx - state.ox) / state.scale, iy = (my - state.oy) / state.scale;
  const factor = ev.deltaY < 0 ? 1.2 : 1 / 1.2;
  state.scale = Math.min(16, Math.max(0.1, state.scale * factor));
  state.ox = mx - ix * state.scale;
  state.oy = my - iy * state.scale;
  draw();
}, { passive: false });

cv.addEventListener("mousedown", (ev) => {
  const panning = ev.button === 1 || (ev.button === 0 && state.mode === "pan");
  if (panning) {
    drag = { ox: state.ox, oy: state.oy, x: ev.clientX, y: ev.clientY };
    cv.style.cursor = "grabbing";
    return;
  }
  if (ev.button === 2) { deleteAt(ev); draw(); return; }
  if (ev.button !== 0 || !state.img) return;
  if (state.mode === "cal") {
    const hasA = state.calPts.find(p => p.which === "A");
    const hasB = state.calPts.find(p => p.which === "B");
    const which = state.pendingCal || (hasA && !hasB ? "B" : "A");
    state.pendingCal = null;
    setPoint(which, ev);
    return;
  }
  applyClick(ev);
  drag = { paint: true };
});

cv.addEventListener("mousemove", (ev) => {
  if (drag && (drag.ox !== undefined)) {
    state.ox = drag.ox + (ev.clientX - drag.x);
    state.oy = drag.oy + (ev.clientY - drag.y);
    draw();
    return;
  }
  if (drag && drag.paint) { applyClick(ev); return; }
  if (state.cal && state.img) {
    const { ix, iy } = toImg(ev);
    state.hover = imgToWorld(ix, iy);
    draw();
  }
});

window.addEventListener("mouseup", () => {
  if (drag && drag.paint) drag = null;
  else if (drag) drag = null;
  cv.style.cursor = state.mode === "pan" ? "grab" : "crosshair";
});

cv.addEventListener("contextmenu", (ev) => ev.preventDefault());

window.addEventListener("keydown", (ev) => {
  const t = ev.target.tagName;
  if (t === "INPUT" || t === "SELECT" || t === "TEXTAREA") return;
  if (ev.ctrlKey && ev.key.toLowerCase() === "s") { ev.preventDefault(); save(); return; }
  if (ev.ctrlKey && ev.key.toLowerCase() === "z") { ev.preventDefault(); undoLast(); return; }
  switch (ev.key) {
    case "1": setMode("cal"); break;
    case "2": setMode("height"); break;
    case "3": setMode("block"); break;
    case "4": setMode("pan"); break;
    case "+": case "=": state.heightVal++; $("heightVal").value = state.heightVal; break;
    case "-": state.heightVal--; $("heightVal").value = state.heightVal; break;
  }
});

function setMode(mode) {
  state.mode = mode;
  for (const id of ["mCal", "mHeight", "mBlock", "mPan"])
    $(id).classList.toggle("on", id === "m" + mode[0].toUpperCase() + mode.slice(1).toLowerCase());
  cv.style.cursor = mode === "pan" ? "grab" : "crosshair";
}

/* ---------- wiring ---------- */

$("worlds").addEventListener("change", () => loadWorld($("worlds").value));
$("newWorld").addEventListener("click", async () => {
  const name = prompt("new world name");
  if (!name) return;
  try { await api("/api/world_new", post({ name })); await loadWorlds(name); }
  catch (e) { log("create failed: " + e.message); }
});
$("shots").addEventListener("change", () => { if ($("shots").value) loadShot($("shots").value); });
$("uploadBtn").addEventListener("click", () => $("upload").click());
$("upload").addEventListener("change", async (ev) => {
  const file = ev.target.files[0];
  if (!file) return;
  const data = await new Promise((ok) => {
    const fr = new FileReader();
    fr.onload = () => ok(fr.result);
    fr.readAsDataURL(file);
  });
  try {
    const res = await api("/api/shot", post({ world: state.world, name: file.name, data }));
    await loadWorld(state.world);
    $("shots").value = res.file;
    await loadShot(res.file);
  } catch (e) { log("upload failed: " + e.message); }
  ev.target.value = "";
});
$("overlayFile").addEventListener("change", (ev) => {
  const file = ev.target.files[0];
  if (!file) { state.overlay = null; draw(); return; }
  const im = new Image();
  im.onload = () => { state.overlay = im; draw(); };
  im.src = URL.createObjectURL(file);
});
$("overlayAlpha").addEventListener("input", () => {
  state.overlayAlpha = Number($("overlayAlpha").value) / 100; draw();
});
$("plane").addEventListener("change", () => {
  state.plane = $("plane").value; state.cal = null; state.calPts = [];
  updCalState(); draw();
});
$("zFixed").addEventListener("change", () => { state.zFixed = Number($("zFixed").value); });
$("heightVal").addEventListener("change", () => { state.heightVal = Number($("heightVal").value); });
$("conf").addEventListener("change", () => { state.conf = $("conf").value; });
$("calA").addEventListener("click", () => {
  setMode("cal"); state.pendingCal = "A";
  log("click the image where point A is");
});
$("calB").addEventListener("click", () => {
  setMode("cal"); state.pendingCal = "B";
  log("click the image where point B is");
});
$("undo").addEventListener("click", undoLast);
$("save").addEventListener("click", save);
$("mCal").addEventListener("click", () => setMode("cal"));
$("mHeight").addEventListener("click", () => setMode("height"));
$("mBlock").addEventListener("click", () => setMode("block"));
$("mPan").addEventListener("click", () => setMode("pan"));

const PALETTE = PALETTE_DATA;
$("palette").innerHTML = Object.entries(PALETTE).map(([name, [stateVal, verified]]) =>
  `<option${verified ? "" : " data-doc=1"}>${name}</option>`).join("");

function resize() {
  const r = cv.parentElement.getBoundingClientRect();
  cv.width = Math.floor(r.width);
  cv.height = Math.floor(r.height);
  draw();
}
window.addEventListener("resize", resize);
resize();
loadWorlds().catch(e => log("startup failed: " + e.message));
</script>
</body>
</html>
"""


def build_page():
    palette = {name: [state, verified] for name, (state, verified) in tt.PALETTE.items()}
    return PAGE.replace("PALETTE_DATA", json.dumps(palette))


# --------------------------------------------------------------------------
# HTTP layer


class Handler(BaseHTTPRequestHandler):
    server_version = "terrain-annotator/1.0"

    def log_message(self, fmt, *args):  # quiet
        pass

    def _json(self, code, payload):
        body = json.dumps(payload).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _error(self, code, message):
        self._json(code, {"error": message})

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        query = urllib.parse.parse_qs(url.query)
        path = url.path
        try:
            if path == "/":
                body = build_page().encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            if path == "/api/worlds":
                os.makedirs(tt.WORLDS, exist_ok=True)
                worlds = sorted(d for d in os.listdir(tt.WORLDS)
                                if os.path.isdir(os.path.join(tt.WORLDS, d))
                                and not d.startswith("."))
                self._json(200, {"worlds": worlds})
                return
            if path == "/api/world":
                name = query.get("name", [""])[0]
                data = load_world_data(name)
                self._json(200, data)
                return
            if path == "/api/cal":
                name = query.get("world", [""])[0]
                shot = query.get("shot", [""])[0]
                cal = read_cal(name, shot)
                self._json(200, {"cal": cal})
                return
            if path.startswith("/shots/"):
                self._serve_shot(path[len("/shots/"):])
                return
            self._error(404, "not found")
        except Exception as err:  # noqa: BLE001 - report, don't crash
            self._error(400, str(err))

    def _serve_shot(self, rest):
        parts = rest.split("/", 1)
        if len(parts) != 2:
            return self._error(404, "bad shot path")
        world, fname = urllib.parse.unquote(parts[0]), urllib.parse.unquote(parts[1])
        d = tt.world_dir(world)
        shots = os.path.join(d, "shots")
        target = os.path.realpath(os.path.join(shots, os.path.basename(fname)))
        if not target.startswith(os.path.realpath(shots) + os.sep):
            return self._error(403, "path escape")
        if not os.path.isfile(target):
            return self._error(404, "no such shot")
        mime = mimetypes.guess_type(target)[0] or "application/octet-stream"
        with open(target, "rb") as fh:
            body = fh.read()
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        url = urllib.parse.urlparse(self.path)
        try:
            length = int(self.headers.get("Content-Length", "0"))
            payload = json.loads(self.rfile.read(length) or b"{}")
            if url.path == "/api/world_new":
                tt.ensure_world(payload.get("name", ""))
                self._json(200, {"ok": True})
                return
            if url.path == "/api/shot":
                file = store_shot(payload["world"], payload["name"], payload["data"])
                self._json(200, {"file": file})
                return
            if url.path == "/api/cal":
                write_cal(payload["world"], payload["shot"], payload["cal"])
                self._json(200, {"ok": True})
                return
            if url.path == "/api/save":
                d = tt.ensure_world(payload["world"])
                meta = payload.get("meta")
                if meta is not None:
                    existing = tt.read_world_toml(os.path.join(d, "world.toml"))
                    for key in ("seed", "terrain"):
                        value = meta.get(key)
                        if value is None or value == "":
                            continue
                        try:
                            existing[key] = int(value)
                        except (TypeError, ValueError):
                            raise ValueError(f"bad {key}: {value!r}")
                    tt.write_world_toml(os.path.join(d, "world.toml"), existing)
                existing_cols = tt.read_columns(os.path.join(d, "columns.csv"))
                for key in payload.get("deleted_columns", []):
                    x, z = (int(v) for v in key.split(",")[:2])
                    existing_cols.pop((x, z), None)
                columns = {(int(r["x"]), int(r["z"])): r
                           for r in payload.get("columns", [])}
                merged_cols = tt.merge_columns(existing_cols, columns)
                existing_cells = tt.read_cells(os.path.join(d, "cells.csv"))
                for key in payload.get("deleted_cells", []):
                    x, y, z = (int(v) for v in key.split(",")[:3])
                    existing_cells.pop((x, y, z), None)
                cells = {(int(r["x"]), int(r["y"]), int(r["z"])): r
                         for r in payload.get("cells", [])}
                merged_cells = tt.merge_cells(existing_cells, cells)
                tt.save_world(payload["world"], columns=merged_cols, cells=merged_cells)
                self._json(200, {"columns": len(merged_cols), "cells": len(merged_cells)})
                return
            self._error(404, "not found")
        except Exception as err:  # noqa: BLE001
            self._error(400, str(err))


# --------------------------------------------------------------------------
# storage helpers


def load_world_data(name):
    d = tt.ensure_world(name)
    meta = dict(tt.read_world_toml(os.path.join(d, "world.toml")))
    if meta.get("seed") is not None:
        meta["seed"] = str(meta["seed"])  # u64 must not cross JSON as a JS Number
    columns = list(tt.read_columns(os.path.join(d, "columns.csv")).values())
    cells = list(tt.read_cells(os.path.join(d, "cells.csv")).values())
    shots_dir = os.path.join(d, "shots")
    shots = sorted(
        f for f in os.listdir(shots_dir)
        if not f.endswith(".json") and not f.startswith(".")
        and mimetypes.guess_type(f)[0].startswith("image/")
    ) if os.path.isdir(shots_dir) else []
    return {"meta": meta, "columns": columns, "cells": cells, "shots": shots}


def store_shot(world, filename, data_url):
    match = re.match(r"data:(image/[a-zA-Z0-9.+-]+);base64,(.*)$", data_url, re.S)
    if not match:
        raise ValueError("not an image data URL")
    mime, b64 = match.groups()
    ext = mimetypes.guess_extension(mime) or ".png"
    stem = re.sub(r"[^A-Za-z0-9._-]+", "_", os.path.splitext(os.path.basename(filename))[0])
    if not stem:
        raise ValueError("bad shot name")
    d = tt.ensure_world(world)
    path = os.path.join(d, "shots", stem + ext)
    with open(path, "wb") as fh:
        fh.write(base64.b64decode(b64))
    return stem + ext


def cal_path(world, shot):
    d = tt.ensure_world(world)
    return os.path.join(d, "shots", os.path.basename(shot) + ".json")


def read_cal(world, shot):
    try:
        with open(cal_path(world, shot), encoding="utf-8") as fh:
            return json.load(fh)
    except (FileNotFoundError, json.JSONDecodeError):
        return None


def write_cal(world, shot, cal):
    path = cal_path(world, shot)
    tt.write_text(path, json.dumps(cal, indent=2) + "\n")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--no-browser", action="store_true")
    args = parser.parse_args(argv)

    os.makedirs(tt.WORLDS, exist_ok=True)
    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    url = f"http://127.0.0.1:{args.port}/"
    print(f"terrain annotator serving {url} (Ctrl-C stops)")
    if not args.no_browser:
        try:
            webbrowser.open(url)
        except Exception:  # headless is fine
            pass
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
