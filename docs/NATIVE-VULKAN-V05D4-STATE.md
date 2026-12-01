# V05D4 configured graphics state gate

Independent recorded stream uses two pipeline state identities (additive
red-only and replace green/alpha) and three offset rectangles across
two real submissions. The second draw overlaps the first, the third
reuses the first pipeline in a later submission. Initial pixels
(250,20,30,40) expose saturation and untouched components. Every pixel
and surrounding guards checked, plus independent exact wire lowering.
Seven invalid state/rectangle/root/layout cases and one valid incorrect
fragment shader must reject. No new shader source required. CI runs
staged mode; hardware uses device-only buffers.

This is a configurable persistent color state subset: full viewport,
bounded rectangular scissor, RGBA masks, replace or additive RGB with
alpha replacement. General guest geometry, depth/stencil persistence,
arbitrary blend factors, multisample state and translated graphics
stages remain open. No title or performance claim.
