// Parsing helpers for `footprint -j` output (shape captured in fixtures/footprint-sample.json).

export function totalsFromFootprintJson(json) {
  const unit = Number(json["bytes per unit"]) || 1;
  return (json.processes ?? []).map((p) => ({
    pid: Number(p.pid),
    name: String(p.name),
    bytes: Number(p.footprint) * unit,
  }));
}

export function sumMB(rows) {
  const bytes = rows.reduce((s, r) => s + r.bytes, 0);
  return Math.round((bytes / 1048576) * 10) / 10;
}
