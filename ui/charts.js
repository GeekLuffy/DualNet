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
  const lineHi = cssVar("--line-hi") || "#2f3646";
  const textCol = cssVar("--text") || "#f3f4f6";
  const mutedCol = cssVar("--muted") || "#71788a";
  const emCol = cssVar("--emerald") || "#10b981";

  // Draw links & animated pulses
  nodes.forEach((n, idx) => {
    const y = ((idx + 1) / (nodes.length + 1)) * h;
    const rate = n.rx_mbps + n.tx_mbps;
    const color = (!running || !n.online || n.cap_reached) ? lineHi : colors[idx % colors.length];

    ctx.strokeStyle = color;
    ctx.lineWidth = rate > 0.1 ? 2 : 1.25;
    ctx.globalAlpha = rate > 0.1 ? 0.9 : 0.65;
    ctx.beginPath();
    ctx.moveTo(leftX + 54, h / 2);
    ctx.bezierCurveTo(leftX + 120, h / 2, midX - 120, y, midX - 92, y);
    ctx.moveTo(midX + 92, y);
    ctx.bezierCurveTo(midX + 120, y, rightX - 120, h / 2, rightX - 54, h / 2);
    ctx.stroke();
    ctx.globalAlpha = 1;

    if (running && rate > 0.05) {
      const speed = Math.min(0.06, 0.012 + rate * 0.0005);
      for (let p = 0; p < 3; p++) {
        const t = ((animPhase * (1 + idx * 0.12) * (speed * 38)) + p / 3) % 1;
        const px = (leftX + 54) + (rightX - 54 - (leftX + 54)) * t;
        const py = t < 0.5 ? h / 2 + (y - h / 2) * (t * 2) : y + (h / 2 - y) * ((t - 0.5) * 2);
        ctx.fillStyle = color;
        ctx.beginPath(); ctx.arc(px, py, 2.5, 0, Math.PI * 2); ctx.fill();
      }
    }

    // Two-line middle uplink node
    ctx.fillStyle = surfCol;
    ctx.strokeStyle = color;
    ctx.lineWidth = 1;
    ctx.fillRect(midX - 92, y - 14, 184, 28);
    ctx.strokeRect(midX - 92, y - 14, 184, 28);
    ctx.textAlign = "center";
    ctx.fillStyle = textCol;
    ctx.font = "bold 10px monospace";
    ctx.fillText(n.label.slice(0, 18), midX, y - 2);
    ctx.fillStyle = mutedCol;
    ctx.font = "9px monospace";
    const pct = totalRate > 0.05 ? `${((rate / totalRate) * 100).toFixed(0)}%` : "0%";
    ctx.fillText(`${pct} · ${rate.toFixed(1)} Mbps`, midX, y + 10);
  });

  // Left & Right endpoint boxes
  const drawEnd = (cx, lbl, sub) => {
    ctx.fillStyle = surfCol;
    ctx.strokeStyle = running ? emCol : lineHi;
    ctx.fillRect(cx - 54, h / 2 - 15, 108, 30);
    ctx.strokeRect(cx - 54, h / 2 - 15, 108, 30);
    ctx.fillStyle = textCol;
    ctx.font = "bold 10px monospace";
    ctx.textAlign = "center";
    ctx.fillText(lbl, cx, h / 2 - 2);
    ctx.fillStyle = mutedCol;
    ctx.font = "9px monospace";
    ctx.fillText(sub, cx, h / 2 + 10);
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
    leg.innerHTML += `<span style="color:${c}">■ ${i.label} ${cur.toFixed(1)}M</span>`;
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
  tip.innerHTML = `<div style="color:var(--muted)">t-${59 - hoverIdx}s</div>` + lastIfaces.map((i, idx) =>
    `<div style="color:${colors[idx % colors.length]}">${i.label}: ${((store[i.name] || [])[hoverIdx] || 0).toFixed(2)} Mbps</div>`
  ).join("");
  tip.style.display = "block";
  tip.style.left = Math.min(r.width - 140, Math.max(10, x + 10)) + "px";
  tip.style.top = "10px";
  drawChart(lastIfaces);
});
sc.addEventListener("mouseleave", () => { hoverIdx = -1; tip.style.display = "none"; drawChart(lastIfaces); });
