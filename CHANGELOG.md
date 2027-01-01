# Changelog

## Unreleased

**New: change an uploaded avatar**
- **Edit uploaded…** in the Upload panel makes an avatar on VRChat public or private, and changes its
  name, description and picture, without building and uploading it again. The picture can be what the
  3D view shows or a PNG file.
- Claude Code can do the same (`edit_uploaded_avatar`).

## 0.0.7

**Fixed**
- With **Optimize** on, materials animated by an object inside the avatar with its own Animator or
  Animation component, such as a glowing pet, keep moving. Their values became fixed.

## 0.0.6

**New: optimize for rendering or for size**
- **Optimize** in the settings is a choice now. **Rendering** does what it did before: each material
  gets its own shader with only what it uses. That is the fastest to draw, but many shaders can make
  the file bigger. With **Size** materials share shaders, so the file gets smaller.
- An avatar with 20 lilToon materials has 3.7 MB without Optimize, 2.7 MB with **Size** and 4.9 MB
  with **Rendering**. With 0.0.5 it had 6.2 MB, because the original shaders stayed in the file for
  materials that only a menu shows, such as other eyes.
- If Optimize was on, it is set to **Rendering** now. For Claude Code the option is "rendering" or
  "size" instead of true.

**New: Unity's shaders in one click**
- Unbound needs Unity's built-in shaders, and you had to find and unpack them yourself. Now it offers
  to download them from Unity's site (0.5 MB) when you open an avatar and they are missing. The
  settings have the same button, under Folders.

**Fixed**
- Avatars of more than 32 MB before compression can be uploaded. VRChat refused them, because Unbound
  cut their data into several blocks and Unity always makes one. **Optimize** can push an avatar over
  that size, so it looked as if it was the cause. Upload refused avatars again with this version.
- If the folder you chose for those shaders is gone, Unbound says so. Avatars opened with an
  empty 3D view instead.

## 0.0.5

**Faster**
- Our two test avatars, which are VRM files, open in about 0.2 seconds instead of 1, and in 1 second
  instead of 2 to 3 the first time. FBX, glTF and PMX files go through the same steps.
- Builds with LZMA, which uploads use, take 1.5 to 2 seconds for them instead of 5 to 7, and about half
  as long as before the first time, when shaders have to be compiled. The files are up to 1.5% bigger
  for it.

**Smaller optimized builds**
- With **Optimize** on, textures and meshes are now changed a little so that they pack smaller. On
  our two test avatars the file became 28% and 55% smaller, without a visible difference in pictures.
- Textures without see-through parts that were saved with them take half the graphics memory.
- Textures and meshes that an avatar has more than once are kept once.

## 0.0.4

**Smoother 3D view**
- Edges, thin lines and hair no longer look jagged. The view sharpens as soon as it is
  still; while you move the camera or play an animation it draws a lighter picture.
- Pictures that Claude Code renders have smoother edges too.
- An avatar that stands still in play mode is no longer drawn again and again.
- This takes more graphics memory: about 170 MB in our tests.

**Fixed**
- Windows' list of apps shows the right version after Unbound updates itself. If you installed 0.0.3
  with the `.msi`, run the one of this version once to get this.

## 0.0.3

**New: an installer**
- There is an `.msi` beside the zip now. It installs Unbound for you only, without administrator
  rights, and adds it to the Start menu. Updates work the same as with the zip.
- Unbound isn't signed yet, so Smart App Control blocks it. The README says how to turn that off and
  what it means for your PC.

**Fixed**
- Avatars made from VRM, glTF, FBX and PMX files can have toggles. Adding one failed with "the avatar
  descriptor lists no FX layer".

**Also**
- The README has pictures.

## 0.0.2

**New: optimized builds**
- Turn on **Optimize** under Builds in the settings (off by default) and the avatar you build or
  upload is made smaller and cheaper to draw. Your project stays as it is.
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
