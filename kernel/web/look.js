// CATIA V5 look: every colour and light constant of the viewport, shared by the WebGL path (gl.js) and the CPU
// renderer (raster.js, kcore::raster::Look). RGB 0-255.
export const LOOK = {
  part: [210, 210, 255],        // default solid colour
  edge: [0, 0, 0],              // sharp and boundary edges
  bgTop: [50, 70, 110],         // graduated background, top
  bgBottom: [200, 210, 225],    // and bottom
  light: [0.4, 0.6, 1.0],       // direction toward the light, view space (a headlight from the upper right)
  ambient: 0.35,                // diffuse = ambient + (1 - ambient) * max(n.l, 0)
  specular: 0.3, shininess: 40, // Blinn-Phong highlight (strength, exponent)
  select: [255, 150, 30],       // selected instances (mixed into the part colour)
  selectMix: 0.7,
  hover: [90, 190, 255],        // the face under the cursor (pre-highlight)
  hoverMix: 0.55,
  section: [200, 40, 0],        // the curves where a section plane cuts the parts
};
/** how tangent edges are drawn: how far their colour goes to the edge colour */
export const SMOOTH_EDGES = { hidden: 0, half: 0.5, full: 1 };
