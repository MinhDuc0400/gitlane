// Parsing helpers for `footprint -j` output (shape captured in fixtures/footprint-sample.json).

export function totalsFromFootprintJson(json) {
  const unit = Number(json["bytes per unit"]) || 1;
  return (json.processes ?? []).map((p) => {
    const bytes = Number(p.footprint) * unit;
    const peak = Number(p.auxiliary?.phys_footprint_peak) * unit;
    return {
      pid: Number(p.pid),
      name: String(p.name),
      bytes,
      peakBytes: Number.isFinite(peak) ? Math.max(peak, bytes) : bytes,
    };
  });
}

// Sizes are MiB (1048576 bytes); the names keep the historical "MB" spelling.
const toMB = (bytes) => Math.round((bytes / 1048576) * 10) / 10;

export function sumMB(rows) {
  return toMB(rows.reduce((s, r) => s + r.bytes, 0));
}

// Sum of per-process peaks: an upper bound, since peaks need not coincide.
export function sumPeakMB(rows) {
  return toMB(rows.reduce((s, r) => s + (r.peakBytes ?? r.bytes), 0));
}
