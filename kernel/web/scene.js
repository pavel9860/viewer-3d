// The one scene tree of the page. Every format arrives as the viewer's mesh file with a TREE section in this layout (written
// by cadcore/src/core/viewmesh.cpp for decoded files and kernel/step/src/assembly.rs for STEP assemblies):
//   {format, unit_to_mm, warnings: [string], nodes: Node, instances: [{name, tri: [first, count], face: [first, count], edge?: [first, count]}]}
//   Node = {name, inst: instance index or -1, kids: [Node], props?: [[key, value]]}
// `normalizeTree` checks it against the mesh and fills what a writer may leave out, so the rest of the page has one shape to read.

/** @returns the tree with defaults filled; throws an Error naming the first thing that does not hold */
export function normalizeTree(tree, name, nt, ne = 0) {
  const t = tree ?? { format: 'mesh', nodes: { name, inst: 0, kids: [] }, instances: [{ name, tri: [0, nt], edge: [0, ne], face: [0, 0] }] };
  const bad = (m) => { throw new Error('scene tree: ' + m); };
  if (typeof t.nodes !== 'object' || !Array.isArray(t.instances)) bad('nodes and instances are required');
  const out = { format: t.format ?? 'unknown', unit_to_mm: t.unit_to_mm ?? 1, warnings: t.warnings ?? [], nodes: t.nodes, instances: t.instances };
  if (!(out.unit_to_mm > 0)) bad(`unit_to_mm ${out.unit_to_mm}`);
  if (!Array.isArray(out.warnings) || out.warnings.some((w) => typeof w !== 'string')) bad('warnings must be strings');
  const used = new Set();
  const walk = (n, depth) => {
    if (depth > 512) bad('deeper than 512');
    if (typeof n.name !== 'string' || !Array.isArray(n.kids)) bad('a node needs name and kids');
    n.inst = n.inst ?? -1;
    n.props = n.props ?? [];
    if (n.inst >= 0) { if (n.inst >= out.instances.length || used.has(n.inst)) bad(`instance ${n.inst} missing or used twice`); used.add(n.inst); }
    n.kids.forEach((k) => walk(k, depth + 1));
  };
  walk(out.nodes, 0);
  if (used.size !== out.instances.length) bad(`${out.instances.length - used.size} instances belong to no node`);
  let end = 0;
  for (const [i, x] of out.instances.entries()) {
    if (!Array.isArray(x.tri) || x.tri[0] < end) bad(`instance ${i}: triangle ranges must ascend without overlap`);
    end = x.tri[0] + x.tri[1];
    if (end > nt) bad(`instance ${i} ends at triangle ${end} of ${nt}`);
    x.face ??= [0, 0]; x.edge ??= [0, 0];
  }
  return out;
}

/** the leaf instances below a node, in tree order */
export function instancesOf(n) { return [...(n.inst >= 0 ? [n.inst] : []), ...n.kids.flatMap(instancesOf)]; }
