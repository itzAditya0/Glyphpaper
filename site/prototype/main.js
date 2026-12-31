// Prototype: turns this page into Glyphpaper characters with the app's own shader (src/ascii.wgsl).
const RAMP = `$@B%8&WM#*oahkbdpqwmZO0QLCJUYXzcvunxrjft/\\|()1{}[]?-_+~<>i!lI;:,"^\`'. `;
const FIRST = 32, COUNT = 95, SUB = 8; // SUB: source px per text cell side, so 4 x 4 per picture cell
const root = document.documentElement;
const canvas = document.querySelector('canvas');
const toggles = [...document.querySelectorAll('.toggle')];
const stats = document.querySelector('#stats');
const video = document.querySelector('video');
const still = matchMedia('(prefers-reduced-motion: reduce)');

document.querySelector('#copy').onclick = async e => {
  const b = e.currentTarget;
  try {
    await navigator.clipboard.writeText('brew install --cask itzAditya0/tap/glyphpaper');
    b.textContent = '[ copied ]';
  } catch {
    b.textContent = '[ select it and press Cmd+C ]';
  }
  setTimeout(() => { b.textContent = '[ copy ]'; measure(); }, 1600);
  measure();
};

let gpu, cols, rows, cw, ch, cellW, cellH; // cw/ch in CSS px, cellW/cellH in device px
let text = [], big = [];                   // the page's characters, in document cells / px
let letters, push, speed;
const source = new OffscreenCanvas(1, 1);
const ctx = source.getContext('2d', { willReadFrequently: false });

// ---------- layout: one grid for the page and the characters ----------

function snapGrid() {
  const dpr = devicePixelRatio;
  cellW = Math.round(4.5 * dpr) * 2; cellH = Math.round(9.5 * dpr) * 2; // even: pictures use half-size cells
  cw = cellW / dpr; ch = cellH / dpr;
  root.style.setProperty('--cw', cw + 'px');
  root.style.setProperty('--ch', ch + 'px');
  cols = Math.ceil(innerWidth / cw); rows = Math.ceil(innerHeight / ch);
  const margin = innerWidth > 1000 ? 6 : 4;
  root.style.setProperty('--k', Math.max(2, Math.min(8, Math.floor((innerWidth / cw - 2 * margin) / 18))));
}

// Where every character of the page sits. Runs on layout changes only.
function measure() {
  text = []; big = [];
  const range = document.createRange();
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let n; (n = walk.nextNode());) {
    const el = n.parentElement;
    if (!n.data.trim() || el.closest('script, #stats, [hidden]')) continue;
    const fixed = !!el.closest('header'), sy = fixed ? 0 : scrollY;
    const css = getComputedStyle(el), isBig = !!el.closest('.big');
    const color = parseInt(css.getPropertyValue('--screen').trim().slice(1), 16);
    for (let i = 0; i < n.data.length; i++) {
      if (/\s/.test(n.data[i])) continue;
      range.setStart(n, i); range.setEnd(n, i + 1);
      const r = range.getBoundingClientRect();
      if (!r.width) continue;
      if (isBig) big.push({ c: n.data[i], x: r.left, y: r.top + sy, font: `bold ${css.fontSize} "PT Mono", Menlo, monospace` });
      else text.push({
        code: n.data.charCodeAt(i), x: Math.round(r.left / cw), y: Math.round((r.top + r.bottom) / 2 / ch + sy / ch - .5),
        fixed, link: el.closest('a, button'), color: (color >> 16) | (color & 0xff00) | ((color & 0xff) << 16),
      });
    }
  }
  const px = el => { const r = el.getBoundingClientRect(); return { x: r.left, y: r.top + scrollY, w: r.width, h: r.height }; };
  measure.video = px(video);
  measure.rules = [...document.querySelectorAll('hr')].map(px);
}

const put = (x, y, code, rgb) => {
  if (x >= 0 && x < cols && y >= 0 && y < rows && code >= FIRST && code < FIRST + COUNT) letters[y * cols + x] = ((rgb << 8) | (code - FIRST + 1)) >>> 0;
};

function drawPage() {
  const top = Math.round(scrollY / ch), y0 = top * ch;
  // Pictures and headlines: painted small, for the shader to average into cells.
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.fillStyle = '#000';
  ctx.fillRect(0, 0, source.width, source.height);
  ctx.setTransform(SUB / cw, 0, 0, SUB / ch, 0, 0);
  const v = measure.video;
  if (video.readyState > 1) {
    const s = Math.max(v.w / video.videoWidth, v.h / video.videoHeight), sw = v.w / s, sh = v.h / s;
    ctx.drawImage(video, (video.videoWidth - sw) * .5, (video.videoHeight - sh) * .2, sw, sh, v.x, v.y - y0, v.w, v.h);
  }
  const g = ctx.createLinearGradient(6 * cw, 0, Math.min(innerWidth, 126 * cw), 0);
  g.addColorStop(0, '#5fe3ee'); g.addColorStop(.45, '#ffffff'); g.addColorStop(1, '#f05fe0');
  ctx.fillStyle = g;
  for (const b of big) {
    if (b.y - y0 > innerHeight || b.y - y0 < -200) continue;
    if (ctx.font !== b.font) ctx.font = b.font;
    ctx.fillText(b.c, b.x, b.y - y0 + (b.up ??= ctx.measureText('M').fontBoundingBoxAscent));
  }
  ctx.fillStyle = '#000';
  ctx.fillRect(0, 0, innerWidth, 3 * ch);

  // Small text and lines: one character each, exactly where the page has them.
  letters.fill(0);
  for (const r of measure.rules) {
    const y = Math.round(r.y / ch) - top, a = Math.round(r.x / cw), z = Math.round((r.x + r.w) / cw) - 1;
    for (let x = a; x <= z; x++) put(x, y, x === a || x === z ? 43 : 45, 0x6b7a4a);
  }
  for (let y = 0; y < rows; y++) if (!((y + top) & 1)) { put(1, y, 111, 0x3f4a35); put(cols - 2, y, 111, 0x3f4a35); }
  for (const t of text) if (!t.fixed) put(t.x, t.y - top, t.code, t.link?.matches(':hover, :focus-visible') ? 0xffffff : t.color);
  letters.fill(1, 0, cols * 3); // blank rows under the fixed header
  for (const t of text) if (t.fixed) put(t.x, t.y, t.code, t.link?.matches(':hover, :focus-visible') ? 0xffffff : t.color);
  return top;
}

// ---------- pushing characters around ----------

const pointer = { x: -1e4, y: -1e4, vx: 0, vy: 0 };
let rings = [];
addEventListener('pointermove', e => {
  if (pointer.x > -1e4) { pointer.vx += e.clientX - pointer.x; pointer.vy += e.clientY - pointer.y; }
  pointer.x = e.clientX; pointer.y = e.clientY;
});
addEventListener('pointerdown', e => rings.push({ x: e.clientX, y: e.clientY, r: 0 }));

function shove(dt) {
  if (still.matches) return;
  const R = 130, moved = Math.min(Math.hypot(pointer.vx, pointer.vy), 80);
  for (const r of rings) r.r += 1100 * dt;
  rings = rings.filter(r => r.r < Math.hypot(innerWidth, innerHeight));
  for (let y = 0, i = 0; y < rows; y++) for (let x = 0; x < cols; x++, i += 2) {
    const px = (x + .5) * cw, py = (y + .5) * ch;
    let ax = 0, ay = 0;
    if (moved > 0) {
      const dx = px - pointer.x, dy = py - pointer.y, d = Math.hypot(dx, dy);
      if (d < R) {
        const f = (1 - d / R) ** 2 * moved * 34, n = d || 1;
        ax += dx / n * f + pointer.vx * (1 - d / R) * 9; ay += dy / n * f + pointer.vy * (1 - d / R) * 9;
      }
    }
    for (const r of rings) {
      const dx = px - r.x, dy = py - r.y, d = Math.hypot(dx, dy) || 1, off = Math.abs(d - r.r);
      if (off < 60) { const f = (1 - off / 60) * 260 / (1 + r.r / 500); ax += dx / d * f; ay += dy / d * f; }
    }
    // A damped spring home. Impulses above are per frame's worth of movement, so not times dt.
    speed[i] = (speed[i] + ax * .5) * Math.exp(-7 * dt) - push[i] * 90 * dt;
    speed[i + 1] = (speed[i + 1] + ay * .5) * Math.exp(-7 * dt) - push[i + 1] * 90 * dt;
    push[i] += speed[i] * dt; push[i + 1] += speed[i + 1] * dt;
  }
  pointer.vx = pointer.vy = 0;
}

// ---------- GPU ----------

async function start() {
  const adapter = await navigator.gpu?.requestAdapter();
  if (!adapter) throw new Error('no WebGPU');
  const device = await adapter.requestDevice();
  const code = (await Promise.all(['/src/ascii.wgsl', 'page.wgsl'].map(async u => {
    const r = await fetch(u);
    if (!r.ok) throw new Error(`${u}: ${r.status}`);
    return r.text();
  }))).join('\n');
  const module = device.createShaderModule({ code });
  const format = navigator.gpu.getPreferredCanvasFormat();
  const context = canvas.getContext('webgpu');
  context.configure({ device, format, alphaMode: 'premultiplied' });
  const compute = entryPoint => device.createComputePipelineAsync({ layout: 'auto', compute: { module, entryPoint } });
  const max = { operation: 'max', srcFactor: 'one', dstFactor: 'one' };
  const [cells, tone, sheet, glyph] = await Promise.all([
    compute('cells'), compute('tone'),
    device.createRenderPipelineAsync({ layout: 'auto', vertex: { module, entryPoint: 'vs' }, fragment: { module, entryPoint: 'sheet_fs', targets: [{ format }] } }),
    device.createRenderPipelineAsync({
      layout: 'auto', primitive: { topology: 'triangle-strip' }, vertex: { module, entryPoint: 'page_vs' },
      fragment: { module, entryPoint: 'page_fs', targets: [{ format, blend: { color: max, alpha: max } }] },
    }),
  ]);
  const uniform = size => device.createBuffer({ size, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
  gpu = { device, context, pipes: { cells, tone, sheet, glyph }, u: uniform(160), u2: uniform(160), page: uniform(32), page2: uniform(32), sampler: device.createSampler({ magFilter: 'linear', minFilter: 'linear' }) };
  device.lost.then(() => { fail(); });
}

// The same idea as src/atlas.rs: draw the font once, then sort the ramp by real ink.
function buildAtlas(cellW, cellH) {
  const c = new OffscreenCanvas(cellW * COUNT, cellH), a = c.getContext('2d', { willReadFrequently: true });
  a.font = `${cellW / .6}px "PT Mono", Menlo, monospace`;
  a.fillStyle = '#fff';
  const m = a.measureText('M'), base = Math.round((cellH + m.fontBoundingBoxAscent - m.fontBoundingBoxDescent) / 2);
  for (let i = 0; i < COUNT; i++) {
    a.save(); a.beginPath(); a.rect(i * cellW, 0, cellW, cellH); a.clip();
    a.fillText(String.fromCharCode(FIRST + i), i * cellW, base); a.restore();
  }
  const rgba = a.getImageData(0, 0, c.width, cellH).data, pixels = new Uint8Array(c.width * cellH), ink = new Float64Array(COUNT);
  for (let p = 0; p < pixels.length; p++) { pixels[p] = rgba[p * 4 + 3]; ink[Math.floor(p % c.width / cellW)] += pixels[p]; }
  const ramp = [...RAMP].map(s => s.charCodeAt(0) - FIRST).sort((x, y) => ink[x] - ink[y]);
  return { pixels, ramp: new Uint32Array(ramp) };
}

function resize() {
  snapGrid();
  measure();
  if (!gpu) return;
  const { device, pipes } = gpu;
  canvas.width = cols * cellW; canvas.height = rows * cellH;
  canvas.style.width = cols * cw + 'px'; canvas.style.height = rows * ch + 'px';
  source.width = cols * SUB; source.height = rows * SUB;
  letters = new Uint32Array(cols * rows); push = new Float32Array(cols * rows * 2); speed = new Float32Array(cols * rows * 2);
  gpu.old?.forEach(r => r.destroy());
  const T = GPUTextureUsage, S = GPUBufferUsage;
  const tex = (w, h, format, usage) => device.createTexture({ size: [w, h], format, usage });
  const buf = (size, usage) => device.createBuffer({ size, usage: usage | S.COPY_DST });
  const atlasOf = (w, h) => {
    const { pixels, ramp } = buildAtlas(w, h);
    const texture = tex(w * COUNT, h, 'r8unorm', T.TEXTURE_BINDING | T.COPY_DST), glyphs = buf(ramp.byteLength, S.STORAGE);
    device.queue.writeTexture({ texture }, pixels, { bytesPerRow: w * COUNT }, [w * COUNT, h]);
    device.queue.writeBuffer(glyphs, 0, ramp);
    return { texture, glyphs };
  };
  const one = atlasOf(cellW, cellH), two = atlasOf(cellW / 2, cellH / 2);
  const src = tex(source.width, source.height, 'rgba8unorm', T.TEXTURE_BINDING | T.COPY_DST | T.RENDER_ATTACHMENT);
  const raw = tex(cols * 2, rows * 2, 'rgba8unorm', T.TEXTURE_BINDING | T.STORAGE_BINDING);
  const toned = tex(cols * 2, rows * 2, 'rgba8unorm', T.TEXTURE_BINDING | T.STORAGE_BINDING);
  const lettersBuf = buf(letters.byteLength, S.STORAGE), pushBuf = buf(push.byteLength, S.STORAGE);
  const bind = (pipe, group, map) => device.createBindGroup({ layout: pipe.getBindGroupLayout(group), entries: Object.entries(map).map(([b, r]) => ({ binding: +b, resource: r })) });
  const b = x => ({ buffer: x });
  Object.assign(gpu, {
    old: [src, raw, toned, one.texture, one.glyphs, two.texture, two.glyphs, lettersBuf, pushBuf], src, lettersBuf, pushBuf,
    groups: {
      cells: bind(pipes.cells, 0, { 0: b(gpu.u2), 1: src.createView(), 2: gpu.sampler, 3: raw.createView() }),
      tone: bind(pipes.tone, 0, { 0: b(gpu.u2), 12: raw.createView(), 13: toned.createView() }),
      sheet: [bind(pipes.sheet, 0, { 0: b(gpu.u) }), bind(pipes.sheet, 1, { 0: b(gpu.page) })],
      layers: [[gpu.u2, gpu.page2, two], [gpu.u, gpu.page, one]].map(([u, page, atlas]) => [
        bind(pipes.glyph, 0, { 0: b(u), 4: toned.createView(), 6: atlas.texture.createView(), 7: b(atlas.glyphs) }),
        bind(pipes.glyph, 1, { 0: b(page), 1: b(lettersBuf), 2: b(pushBuf) })]),
    },
  });
  // The app's Uniforms struct, field by field. Auto tone's usual detail and fill.
  const f = new Float32Array(40), i = new Uint32Array(f.buffer);
  f.set([canvas.width, canvas.height, cellW, cellH, cols, rows, 1, 1, 0, 0, 1.15, 0]);
  i[15] = 7; // seed
  f.set([.13, .8, .9, .6], 20); // black, white, gamma, detail
  f[36] = .28; // fill: more than the app's .12, a web page shows the picture smaller
  device.queue.writeBuffer(gpu.u, 0, f);
  f.set([cellW / 2, cellH / 2, cols * 2, rows * 2], 2);
  device.queue.writeBuffer(gpu.u2, 0, f);
}

function frame(top, t, time) {
  const { device, pipes, groups } = gpu;
  const ox = from.x / cw, oy = from.y / ch;
  const reach = Math.max(...[[0, 0], [cols, 0], [0, rows], [cols, rows]].map(([x, y]) => Math.hypot((x - ox) / 2, y - oy)));
  const p = new Float32Array([ox, oy, reach, t, time, top, 0, 0]), split = new Uint32Array(p.buffer, 24, 1);
  split[0] = 1; device.queue.writeBuffer(gpu.page, 0, p);
  split[0] = 2; device.queue.writeBuffer(gpu.page2, 0, p);
  device.queue.writeBuffer(gpu.lettersBuf, 0, letters);
  device.queue.writeBuffer(gpu.pushBuf, 0, push.map(p => p * cellW / cw));
  device.queue.copyExternalImageToTexture({ source }, { texture: gpu.src }, [source.width, source.height]);
  const enc = device.createCommandEncoder();
  const c = enc.beginComputePass();
  for (const k of ['cells', 'tone']) { c.setPipeline(pipes[k]); c.setBindGroup(0, groups[k]); c.dispatchWorkgroups(Math.ceil(cols / 4), Math.ceil(rows / 4)); }
  c.end();
  const r = enc.beginRenderPass({ colorAttachments: [{ view: gpu.context.getCurrentTexture().createView(), loadOp: 'clear', storeOp: 'store', clearValue: [0, 0, 0, 0] }] });
  r.setPipeline(pipes.sheet); groups.sheet.forEach((g, n) => r.setBindGroup(n, g)); r.draw(3);
  r.setPipeline(pipes.glyph); groups.layers.forEach((layer, n) => { layer.forEach((g, k) => r.setBindGroup(k, g)); r.draw(4, cols * rows * (n ? 1 : 4)); });
  r.end();
  device.queue.submit([enc.finish()]);
}

// ---------- set and stop ----------

let on = false, t = 0, last = 0, running = false, from = { x: 0, y: 0 };
const seen = window.__stats = { frames: 0, cpu: 0, fps: 0 };
let mark = 0, count = 0;

function loop(now) {
  const dt = Math.min((now - last) / 1000, 1 / 30);
  last = now;
  t = still.matches ? +on : Math.min(1, Math.max(0, t + (on ? dt / 1.5 : -dt / .9)));
  if (!on && t === 0) { running = false; canvas.style.display = 'none'; push.fill(0); speed.fill(0); return; }
  const before = performance.now();
  shove(dt);
  frame(drawPage(), t, still.matches ? 0 : now / 1000);
  canvas.style.display = 'block';
  root.classList.toggle('live', t === 1);
  seen.cpu = seen.cpu * .95 + (performance.now() - before) * .05;
  seen.frames++; count++;
  if (now - mark > 500) { seen.fps = Math.round(count * 1000 / (now - mark)); mark = now; count = 0; stats.textContent = `prototype: ${seen.fps} fps, ${(cols * rows * 4).toLocaleString('en')} characters`; }
  requestAnimationFrame(loop);
}

function toggle(next, el = toggles[0]) {
  if (!gpu || on === next) return;
  on = next;
  const r = el.getBoundingClientRect();
  from = { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  for (const b of toggles) { b.textContent = on ? b.dataset.on : b.dataset.off; b.setAttribute('aria-pressed', on); }
  stats.hidden = !on;
  root.classList.remove('live');
  if (on) scrollTo({ top: Math.round(scrollY / ch) * ch, behavior: 'instant' }); // line the page up with the rows
  measure();
  if (!running) { running = true; last = mark = performance.now(); count = 0; requestAnimationFrame(loop); }
}
toggles.forEach(b => b.onclick = () => toggle(!on, b));
addEventListener('keydown', e => { if (e.key === 'Escape') toggle(false); });

function fail(e) {
  if (e) console.error(e);
  gpu = null; on = running = false;
  root.classList.remove('live'); canvas.style.display = 'none'; stats.hidden = true;
  toggles.forEach(b => b.hidden = true);
  document.querySelector('#no-gpu').hidden = false;
}

snapGrid();
try { await start(); } catch (e) { fail(e); }
await document.fonts.ready;
resize();
addEventListener('resize', resize);
