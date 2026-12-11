function roundRectPath(ctx, x, y, w, h, r) {
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.lineTo(x + w - r, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + r);
  ctx.lineTo(x + w, y + h - r);
  ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
  ctx.lineTo(x + r, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - r);
  ctx.lineTo(x, y + r);
  ctx.quadraticCurveTo(x, y, x + r, y);
  ctx.closePath();
}

function cubicPt(p0, p1, p2, p3, t) {
  const u = 1 - t;
  return {
    x: u * u * u * p0.x + 3 * u * u * t * p1.x + 3 * u * t * t * p2.x + t * t * t * p3.x,
    y: u * u * u * p0.y + 3 * u * u * t * p1.y + 3 * u * t * t * p2.y + t * t * t * p3.y,
  };
}

function drawPipeline() {
  const canvas = document.getElementById("pipeCanvas");
  const rect = canvas.getBoundingClientRect();
  if (rect.width < 20 || rect.height < 20) return;
  const dpr = window.devicePixelRatio || 1;
  if (canvas.width !== Math.round(rect.width * dpr) || canvas.height !== Math.round(rect.height * dpr)) {
    canvas.width = Math.round(rect.width * dpr);
    canvas.height = Math.round(rect.height * dpr);
  }
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  const w = rect.width, h = rect.height;
  ctx.clearRect(0, 0, w, h);

  const leftX = 96, rightX = w - 96, midX = w / 2;
  const active = lastIfaces.filter(i => i.enabled);
  const nodes = active.length > 0 ? active : [{ label: "NO ACTIVE UPLINK", rx_mbps: 0, tx_mbps: 0, online: false, cap_reached: false }];
  const totalRate = nodes.reduce((a, b) => a + b.rx_mbps + b.tx_mbps, 0);

  const colors = getColors();
  const surfCol = cssVar("--surface") || "#0b0c10";
  const lineCol = cssVar("--line") || "#1d212b";
  const lineHi = cssVar("--line-hi") || "#2f3646";
  const textCol = cssVar("--text") || "#f3f4f6";
  const mutedCol = cssVar("--muted") || "#71788a";
  const emCol = cssVar("--emerald") || "#10b981";

  const pillH = nodes.length >= 3 ? 22 : 26;
  const halfH = pillH / 2;
  const padY = Math.max(halfH + 6, h * 0.2);
  const spanY = Math.max(1, h - padY * 2);

  nodes.forEach((n, idx) => {
    const y = nodes.length === 1 ? h / 2 : padY + (idx / (nodes.length - 1)) * spanY;
    const rate = n.rx_mbps + n.tx_mbps;
    const isFlowing = running && rate > 0.05;
    const color = (!running || !n.online || n.cap_reached) ? lineHi : colors[idx % colors.length];

    const sx = leftX + 56, mxL = midX - 94, mxR = midX + 94, ex = rightX - 56;
    const grad = ctx.createLinearGradient(sx, h / 2, ex, h / 2);
    grad.addColorStop(0, isFlowing ? emCol : color);
    grad.addColorStop(0.5, color);
    grad.addColorStop(1, isFlowing ? emCol : color);

    ctx.strokeStyle = grad;
    ctx.lineWidth = isFlowing ? 1.8 : 1.15;
    ctx.globalAlpha = isFlowing ? 0.85 : 0.45;
    ctx.beginPath();
    ctx.moveTo(sx, h / 2);
    ctx.bezierCurveTo(sx + 56, h / 2, mxL - 56, y, mxL, y);
    ctx.moveTo(mxR, y);
    ctx.bezierCurveTo(mxR + 56, y, ex - 56, h / 2, ex, h / 2);
    ctx.stroke();
    ctx.globalAlpha = 1;

    if (isFlowing) {
      const speed = Math.min(0.055, 0.012 + rate * 0.0005);
      for (let p = 0; p < 2; p++) {
        const t = ((animPhase * (1 + idx * 0.12) * (speed * 34)) + p / 2) % 1;
        const pt = t < 0.5
          ? cubicPt({ x: sx, y: h / 2 }, { x: sx + 56, y: h / 2 }, { x: mxL - 56, y }, { x: mxL, y }, t * 2)
          : cubicPt({ x: mxR, y }, { x: mxR + 56, y }, { x: ex - 56, y: h / 2 }, { x: ex, y: h / 2 }, (t - 0.5) * 2);
        ctx.fillStyle = color;
        ctx.beginPath(); ctx.arc(pt.x, pt.y, 2.2, 0, Math.PI * 2); ctx.fill();
      }
    }

    // Crisp rounded middle uplink pill (no heavy neon blur)
    ctx.fillStyle = surfCol;
    ctx.strokeStyle = isFlowing ? color : lineHi;
    ctx.lineWidth = isFlowing ? 1.35 : 1;
    roundRectPath(ctx, mxL, y - halfH, 188, pillH, 6);
    ctx.fill();
    ctx.stroke();

    ctx.textAlign = "center";
    ctx.fillStyle = textCol;
    ctx.font = "600 10px 'Segoe UI', sans-serif";
    const dispLabel = typeof displayNicName === "function" ? displayNicName(n.name || n.label) : n.label;
    ctx.fillText(dispLabel.slice(0, 18), midX, y - 2);
    ctx.fillStyle = mutedCol;
    ctx.font = "9.5px monospace";
    const pct = totalRate > 0.05 ? `${((rate / totalRate) * 100).toFixed(0)}%` : "0%";
    ctx.fillText(`${pct} · ${rate.toFixed(1)} Mbps`, midX, y + 9);
  });

  // Left & Right rounded endpoint pills
  const drawEnd = (cx, lbl, sub) => {
    ctx.fillStyle = surfCol;
    ctx.strokeStyle = running ? emCol : lineCol;
    ctx.lineWidth = running ? 1.35 : 1;
    roundRectPath(ctx, cx - 56, h / 2 - 15, 112, 30, 6);
    ctx.fill();
    ctx.stroke();

    ctx.fillStyle = textCol;
    ctx.font = "700 10px 'Segoe UI', sans-serif";
    ctx.textAlign = "center";
    ctx.fillText(lbl, cx, h / 2 - 2);
    ctx.fillStyle = mutedCol;
    ctx.font = "9.5px monospace";
    ctx.fillText(sub, cx, h / 2 + 9);
  };
  const leftLbl = routeMode === "tun" ? "SYSTEM TUN" : (routeMode === "sys" ? "SYS PROXY" : "CLIENT PROXY");
  const leftSub = routeMode === "tun" ? "ALL TRAFFIC" : (":" + (document.getElementById("portInput").value || 1080));
  drawEnd(leftX, leftLbl, leftSub);
  drawEnd(rightX, "INTERNET", totalRate.toFixed(1) + " Mbps");
}

function drawChart(ifaces) {
  const canvas = document.getElementById("speedChart");
  const rect = canvas.getBoundingClientRect();
  if (rect.width < 10 || rect.height < 10) return;
  const dpr = window.devicePixelRatio || 1;
  if (canvas.width !== Math.round(rect.width * dpr) || canvas.height !== Math.round(rect.height * dpr)) {
    canvas.width = Math.round(rect.width * dpr);
    canvas.height = Math.round(rect.height * dpr);
  }
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  const w = rect.width, h = rect.height;
  ctx.clearRect(0, 0, w, h);

  const store = mode === "tx" ? txHist : rxHist;
  let maxV = 0.5;
  for (const i of ifaces) for (const v of (store[i.name] || [])) if (v > maxV) maxV = v;
  maxV = maxV <= 0.85 ? 1 : (maxV <= 2 ? Math.ceil(maxV * 2) / 2 : Math.ceil(maxV * 1.15));

  const pL = 42, pR = 10, pT = 12, pB = 18;
  const pW = w - pL - pR, pH = h - pT - pB;

  const colors = getColors();
  const gridCol = cssVar("--line") || "#141822";
  const mutedCol = cssVar("--muted") || "#71788a";
  ctx.strokeStyle = gridCol; ctx.fillStyle = mutedCol; ctx.font = "11px monospace"; ctx.textAlign = "left";
  for (let g = 0; g <= 4; g++) {
    const y = pT + pH * (1 - g / 4);
    ctx.beginPath(); ctx.moveTo(pL, y); ctx.lineTo(w - pR, y); ctx.stroke();
    const val = (maxV * g) / 4;
    ctx.fillText((maxV < 5 ? val.toFixed(1) : val.toFixed(0)) + "M", 4, y + 3);
  }

  const leg = document.getElementById("chartLegend");
  leg.innerHTML = "";
  ifaces.forEach((i, idx) => {
    const c = colors[idx % colors.length];
    const cur = mode === "tx" ? i.tx_mbps : i.rx_mbps;
    const disp = typeof displayNicName === "function" ? displayNicName(i.name || i.label) : i.label;
    leg.innerHTML += `<span style="color:${c}">■ ${disp} ${cur.toFixed(1)}M</span>`;
    const arr = store[i.name] || [];
    if (arr.length < 2) return;
    const pts = arr.map((v, k) => ({ x: pL + (pW * k) / 59, y: pT + pH * (1 - v / maxV) }));
    ctx.save();
    ctx.beginPath();
    ctx.moveTo(pts[0].x, pts[0].y);
    for (let k = 1; k < pts.length - 1; k++) {
      ctx.quadraticCurveTo(pts[k].x, pts[k].y, (pts[k].x + pts[k + 1].x) / 2, (pts[k].y + pts[k + 1].y) / 2);
    }
    ctx.lineTo(pts[pts.length - 1].x, pts[pts.length - 1].y);
    ctx.strokeStyle = c; ctx.lineWidth = 2.1; ctx.stroke();
    ctx.lineTo(pts[pts.length - 1].x, pT + pH); ctx.lineTo(pts[0].x, pT + pH); ctx.closePath();
    const g = ctx.createLinearGradient(0, pT, 0, pT + pH);
    g.addColorStop(0, c + "28"); g.addColorStop(1, c + "00");
    ctx.fillStyle = g; ctx.fill();
    ctx.restore();
  });

  if (hoverIdx >= 0 && ifaces.length > 0) {
    const hx = pL + (pW * hoverIdx) / 59;
    ctx.strokeStyle = "#3f4759"; ctx.setLineDash([3, 3]);
    ctx.beginPath(); ctx.moveTo(hx, pT); ctx.lineTo(hx, pT + pH); ctx.stroke();
    ctx.setLineDash([]);
  }
}

const sc = document.getElementById("speedChart");
const tip = document.getElementById("chartTip");
sc.addEventListener("mousemove", (e) => {
  const r = sc.getBoundingClientRect(), x = e.clientX - r.left;
  if (x < 42 || x > r.width - 10 || lastIfaces.length === 0) { hoverIdx = -1; tip.style.display = "none"; return; }
  hoverIdx = Math.min(59, Math.max(0, Math.round(((x - 42) / (r.width - 52)) * 59)));
  const store = mode === "tx" ? txHist : rxHist;
  const colors = getColors();
  tip.innerHTML = `<div style="color:var(--muted)">t-${59 - hoverIdx}s</div>` + lastIfaces.map((i, idx) => {
    const disp = typeof displayNicName === "function" ? displayNicName(i.name || i.label) : i.label;
    return `<div style="color:${colors[idx % colors.length]}">${disp}: ${((store[i.name] || [])[hoverIdx] || 0).toFixed(2)} Mbps</div>`;
  }).join("");
  tip.style.display = "block";
  tip.style.left = Math.min(r.width - 140, Math.max(10, x + 10)) + "px";
  tip.style.top = "10px";
  drawChart(lastIfaces);
});
sc.addEventListener("mouseleave", () => { hoverIdx = -1; tip.style.display = "none"; drawChart(lastIfaces); });
