# Blue noise of Christoph Peters (CC0-1.0)

- The file: `64_64/LDR_RGBA_0.png` of https://github.com/Calinou/free-blue-noise-textures at commit
  a64e300dcd96b5f8c42494c5e452c1eb409b0efb, a mirror of https://momentsingraphics.de/BlueNoise.html.
  The PNG's md5: b494b9aa6e38c7078cc79ff94b4adfaa.
- `LDR_RGBA_0.bin`: the PNG's 64 x 64 texels as raw bytes, r g b a for each texel, row by row from the top
  (16384 bytes, md5 6456ec2137455fb77d44595d1ef1422d), decoded one time with Pillow, so that the build needs no
  PNG decoder. Each channel holds each value 0 to 255 16 times.
- `LICENSE.txt`: the license of the mirror's folder, as it is there.
- In numidium.exe: the noise of the dither forms A2 and A3 of the W766 dither study (`MGE_XE_DITHER`, a test
  switch; host/src/gamma.rs).
