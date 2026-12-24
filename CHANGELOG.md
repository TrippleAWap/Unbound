# Changelog

## 0.0.2

**New: optimized builds**
- Turn on **Optimize builds** in the settings (off by default) and the avatar you build or upload
  is made smaller and cheaper to draw. Your project stays as it is.
- Meshes that always show together become one. Hidden meshes that nothing can show, blend shapes
  that nothing uses and textures that no shader reads are left out.
- Unlocked shaders such as lilToon get the material's settings built in, unless an animation
  changes them, so what is switched off costs nothing. On our test avatar lilToon's pixel shaders
  went from about 1,270 instructions to about 70, with 870 before and after pictures the same.
- The first optimized build takes longer, since more shaders are compiled.

**New: updates**
- Unbound looks for a newer version at start and shows an **Update** button with what changed.
  Nothing is installed until you press it, and you can turn the check off in the settings.

**Tidier settings**
- The settings are grouped, with the switches in one column and long paths shortened.

**Faster**
- Avatars open and build faster: meshes, textures, shaders and compression use more of the
  processor at the same time.
- The Unity tools' worker starts faster.

**For Claude Code**
- `build_avatar` and `upload_avatar` have a new `optimize` option.

**Know first**
- Optimized avatars were compared in Unbound's own renderer. No built avatar, optimized or not, has
  been loaded in VRChat yet.

## 0.0.1

The first release: open, preview, edit and build VRChat avatars on Windows without Unity.
