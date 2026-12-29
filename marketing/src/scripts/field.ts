// A moving field of text follows the envelope of the dictation sample.
export function animateField(canvas: HTMLCanvasElement, readLevel: () => number) {
  const ctx = canvas.getContext('2d');
  if (!ctx) return;
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  const alphabet = 'sotto+*·−.=/:?!;:~#%&01';
  const random = (n: number) => {
    const x = Math.sin(n * 54.145) * 43758.545;
    return x - Math.floor(x);
  };
  let width = 0, height = 0, frame = 0, last = 0, volume = 0;
  let visible = false;

  function draw(time: number) {
    if (!ctx) return;
    ctx.clearRect(0, 0, width, height);
    const small = width < 700;
    const spacing = small ? 11 : 14;
    const columns = Math.ceil(width / spacing) + 1;
    const rows = Math.ceil(height * .85 / spacing);
    const t = time * .00035;
    volume += ((reduced.matches ? 0 : readLevel()) - volume) * .19;
    ctx.font = (small ? 11 : 15) + 'px ui-monospace, monospace';
    ctx.fillStyle = '#b2ecff';

    for (let col = 0; col <= columns; col++) {
      const x = col / columns;
      const side = Math.abs(x * 2 - 1);
      const crest = Math.pow(side, 1.5) * (small ? .43 : .57);
      const base = (small ? .88 : .84) - crest;
      for (let row = -7; row < rows; row++) {
        const seed = col * 347 + row;
        const depth = row / rows;
        const shimmer = Math.sin(t * 3 + x * 17 + depth * 6);
        const ripple = Math.sin(t * 1.2 - x * 9 + depth * 5) * .055 + shimmer * .043;
        const y = (base + ripple - volume * .085 * side) * height + row * spacing;
        if (y > height + spacing || y < 0) continue;
        const density = Math.min(1, .52 + row * .075);
        const strength = random(seed);
        if (strength > density) continue;
        const fade = Math.max(.1, Math.min(1, (y / height - .08) * 2));
        ctx.globalAlpha = density * fade * (.19 + .43 * strength + shimmer * .15) * (.38 + .62 * side);
        ctx.fillText(alphabet[Math.floor(random(seed + 174) * alphabet.length)], x * width, y);
      }
    }
    ctx.globalAlpha = 1;
  }

  function tick(now: number) {
    if (now - last >= 1000 / 30 - 1) {
      draw(now);
      last = now;
    }
    frame = requestAnimationFrame(tick);
  }

  function update() {
    cancelAnimationFrame(frame);
    const ratio = Math.min(2, window.devicePixelRatio || 1);
    width = canvas.clientWidth;
    height = canvas.clientHeight;
    canvas.width = width * ratio;
    canvas.height = height * ratio;
    ctx?.scale(ratio, ratio);
    if (!visible || document.hidden) return;
    if (reduced.matches) draw(0);
    else tick(performance.now());
  }

  new ResizeObserver(update).observe(canvas);
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    update();
  }).observe(canvas);
  reduced.addEventListener('change', update);
  document.addEventListener('visibilitychange', update);
}
