// A static, seeded desktop wallpaper. Render once and share across previews.
function landscape() {
  const canvas = document.createElement('canvas');
  const w = (canvas.width = 2200),
    h = (canvas.height = 760);
  const ctx = canvas.getContext('2d');
  let seed = 126;
  const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  const sky = ctx.createLinearGradient(0, 0, 0, h * 0.65);
  sky.addColorStop(0, '#e47e66');
  sky.addColorStop(0.55, '#ffb478');
  sky.addColorStop(1, '#ffda94');
  ctx.fillStyle = sky;
  ctx.fillRect(0, 0, w, h);
  const x = w * 0.755,
    y = h * 0.316;
  const glow = ctx.createRadialGradient(x, y, 50, x, y, 650);
  glow.addColorStop(0, '#ffecaaac');
  glow.addColorStop(1, '#ffd58300');
  ctx.fillStyle = glow;
  ctx.fillRect(0, 0, w, h);
  ctx.fillStyle = '#fff2bf';
  ctx.beginPath();
  ctx.arc(x, y, 63, 0, Math.PI * 2);
  ctx.fill();

  function ridge(color, haze, points) {
    const heights = new Float32Array(w + 1);
    function split(a, b, left, right, scale) {
      if (b - a <= 1) {
        heights[a] = left;
        return;
      }
      const mid = (a + b) >> 1;
      const peak = (left + right) / 2 + (random() - 0.5) * scale;
      split(a, mid, left, peak, scale * 0.62);
      split(mid, b, peak, right, scale * 0.62);
    }
    points.slice(1).forEach((value, i) => {
      split(i * 200, (i + 1) * 200, points[i], value, 49);
    });
    const gradient = ctx.createLinearGradient(0, Math.min(...points), 0, Math.max(...points) + 105);
    gradient.addColorStop(0, color);
    gradient.addColorStop(1, haze);
    ctx.fillStyle = gradient;
    ctx.beginPath();
    ctx.moveTo(0, h);
    for (let i = 0; i < w; i++) ctx.lineTo(i, heights[i]);
    ctx.lineTo(w, h);
    ctx.fill();
  }
  ridge('#ec9065', '#ffca87', [265, 302, 230, 301, 341, 305, 354, 320, 365, 277, 309, 226]);
  ridge('#d96850', '#ffb46f', [210, 257, 334, 370, 332, 387, 368, 413, 379, 341, 259, 281]);
  ridge('#b8483c', '#ff9855', [290, 334, 311, 405, 458, 420, 469, 440, 397, 428, 348, 295]);
  ridge('#923135', '#f77943', [278, 385, 407, 461, 480, 529, 505, 489, 466, 389, 371, 312]);
  ridge('#612336', '#ce4f32', [363, 411, 482, 499, 579, 552, 614, 568, 521, 469, 416, 390]);
  ridge('#401c2b', '#922e29', [424, 459, 522, 609, 608, 673, 642, 595, 572, 550, 492, 410]);
  ridge('#251723', '#551f26', [463, 547, 610, 645, 710, 754, 719, 676, 618, 566, 523, 494]);
  ridge('#14141e', '#321520', [551, 603, 678, 730, 786, 850, 794, 746, 712, 641, 601, 527]);
  const frame = ctx.getImageData(0, 0, w, h);
  for (let i = 0; i < frame.data.length; i += 4) {
    const grain = (random() + random() - 1) * 16;
    for (let c = 0; c < 3; c++) frame.data[i + c] += grain;
  }
  ctx.putImageData(frame, 0, 0);
  document.documentElement.style.setProperty(
    '--wallpaper',
    'url(' + canvas.toDataURL('image/jpeg', 0.92) + ')',
  );
}
