// Own line icons for the preview's toolbars: 24 x 24, stroke only, drawn for this viewer (the meaning follows the common
// CAD view commands; nothing is copied from any product). `icon(name)` returns an inline SVG string.
const S = 'fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"';
const ACC = '#c05a00'; // the accent of a drawing (orange: the active part of the symbol)
const PATHS = {
  // Fit All: four corner brackets around a small solid
  fit: `<path ${S} d="M3 8V3h5M16 3h5v5M21 16v5h-5M8 21H3v-5"/><path ${S} d="M8 9l4-2 4 2v6l-4 2-4-2z M8 9l4 2 4-2 M12 11v6"/>`,
  // Pan: four arrows around a centre
  pan: `<path ${S} d="M12 3v18M3 12h18M12 3l-2.5 2.8M12 3l2.5 2.8M12 21l-2.5-2.8M12 21l2.5-2.8M3 12l2.8-2.5M3 12l2.8 2.5M21 12l-2.8-2.5M21 12l-2.8 2.5"/>`,
  // Rotate: a circular arrow around a sphere
  rotate: `<circle ${S} cx="12" cy="12" r="4.2"/><path ${S} stroke="${ACC}" d="M4.5 9.5A8 8 0 0 1 18 6.2M19.5 14.5A8 8 0 0 1 6 17.8"/><path ${S} stroke="${ACC}" d="M18.4 2.6l.2 4-4 .2M5.6 21.4l-.2-4 4-.2"/>`,
  zoomin: `<circle ${S} cx="10" cy="10" r="6"/><path ${S} d="M14.5 14.5L21 21M7 10h6M10 7v6"/>`,
  zoomout: `<circle ${S} cx="10" cy="10" r="6"/><path ${S} d="M14.5 14.5L21 21M7 10h6"/>`,
  // Zoom area: a rectangle with a magnifier
  zoomarea: `<rect ${S} x="3" y="4" width="12" height="10" stroke-dasharray="3 2.4"/><circle ${S} stroke="${ACC}" cx="14" cy="14" r="4.5"/><path ${S} stroke="${ACC}" d="M17.4 17.4L21 21"/>`,
  // Normal view: a face seen head-on with its normal
  normal: `<path ${S} d="M4 14l8-4 8 4-8 4z"/><path ${S} stroke="${ACC}" d="M12 14V3M9.2 6L12 3l2.8 3"/>`,
  // Quick view: an isometric cube
  cube: `<path ${S} d="M12 3l8 4.5v9L12 21l-8-4.5v-9z"/><path ${S} d="M4 7.5l8 4.5 8-4.5M12 12v9"/>`,
  // View mode: a shaded sphere
  shade: `<circle ${S} cx="12" cy="12" r="8"/><path ${S} d="M12 4a8 8 0 0 1 0 16c3-2.5 4.5-5 4.5-8S15 6.5 12 4z" fill="currentColor" fill-opacity=".35"/>`,
  eye: `<path ${S} d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle ${S} cx="12" cy="12" r="2.8"/>`,
  eyeoff: `<path ${S} d="M2.5 12S6 5.5 12 5.5c1.6 0 3 .5 4.2 1.2M21.5 12S18 18.5 12 18.5c-1.6 0-3-.5-4.2-1.2"/><circle ${S} cx="12" cy="12" r="2.8"/><path ${S} stroke="${ACC}" d="M4 20L20 4"/>`,
  // Swap visible space: two squares with exchange arrows
  swap: `<rect ${S} x="3" y="3" width="9" height="9"/><rect ${S} x="12" y="12" width="9" height="9" stroke-dasharray="2 2"/><path ${S} stroke="${ACC}" d="M14 5h5v5M19 5l-5 5M10 19H5v-5M5 19l5-5"/>`,
  // Fly / Examine: a plane / a ring around a point
  fly: `<path ${S} d="M3 13l18-9-6 17-3-7z M12 14l9-10"/>`,
  examine: `<ellipse ${S} cx="12" cy="12" rx="9" ry="4" transform="rotate(-25 12 12)"/><circle ${S} cx="12" cy="12" r="2.4" fill="currentColor"/>`,
  // spec-tree symbols
  // Product: an assembly of two cubes under a frame; Part: one cube with a tag; Body: a solid block; Geometrical set: a folder with a curve and a point
  product: `<path ${S} d="M3 9l5-2.5 5 2.5v5.5l-5 2.5-5-2.5z M3 9l5 2.5 5-2.5 M8 11.5V17"/><path ${S} stroke="${ACC}" d="M13 13l4-2 4 2v4.5l-4 2-4-2z M13 13l4 2 4-2 M17 15v4.5"/>`,
  part: `<path ${S} d="M12 3l8 4.5v9L12 21l-8-4.5v-9z M4 7.5l8 4.5 8-4.5M12 12v9"/><path ${S} stroke="${ACC}" d="M12 3l8 4.5-8 4.5-8-4.5z" fill="${ACC}" fill-opacity=".3"/>`,
  body: `<path ${S} d="M4 9l8-4 8 4v8l-8 4-8-4z M4 9l8 4 8-4 M12 13v8" fill="currentColor" fill-opacity=".18"/>`,
  geoset: `<path ${S} d="M3 7h6l2 2h10v10H3z"/><path ${S} stroke="${ACC}" d="M6 16c3-6 6 2 9-4"/><circle ${S} stroke="${ACC}" cx="16.5" cy="12" r="1.2"/>`,
  instance: `<path ${S} d="M5 6h10v10H5z M9 10h10v10H9z"/>`,
  // Selection filter: a pointer arrow; selection trap: a dashed rectangle with a pointer
  select: `<path ${S} d="M6 3l12 8-5.2 1.2L10 18z"/>`,
  trap: `<rect ${S} x="3" y="4" width="14" height="11" stroke-dasharray="3 2.4"/><path ${S} stroke="${ACC}" d="M13 12l8 5-3.4.8L16 21z"/>`,
  // Sectioning: a solid cut by a plane
  section: `<path ${S} d="M12 3l8 4.5v9L12 21l-8-4.5v-9z"/><path ${S} stroke="${ACC}" d="M3 12l9 5 9-5-9-5z" fill="${ACC}" fill-opacity=".25"/>`,
  caret: `<path ${S} d="M9 6l6 6-6 6"/>`,
  open: `<path ${S} d="M3 7h6l2 2h10v10H3z"/>`,
  camera: `<path ${S} d="M3 8h4l1.5-2h7L17 8h4v11H3z"/><circle ${S} cx="12" cy="13" r="3.4"/>`,
  compass: `<circle ${S} cx="12" cy="12" r="9"/><path ${S} d="M12 5v7l5 3"/>`,
};
export function icon(name, size = 22) {
  return `<svg viewBox="0 0 24 24" width="${size}" height="${size}" aria-hidden="true">${PATHS[name] || ''}</svg>`;
}
export const names = Object.keys(PATHS);
