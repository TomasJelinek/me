# Third-party material

Pinned Hayro 0.9.0 uses Apache-2.0 (the selected branch of Apache-2.0 OR MIT). Enabled features are embed-fonts and embed-cmaps; all other features come from the pinned transitive graph. No native PDF binary, paid SDK, network resolver or system-font lookup is included.

Original notices for the complete pinned cross-platform Cargo metadata graph are retained under notices/, which a Midnight Explorer release packs into the package's `licenses.zip`. This includes optional graph entries as a conservative superset of linked crates. All listed licenses permit development, application use and distribution without mandatory fees, subscriptions or royalties. Retain copyright, license and attribution notices; Unicode terms and combined BSD/MIT requirements still apply. The plugin license does not change the host or public API/SDK license.

Additional bundled assets: hayro-font Foxit/PDFium standard fonts and hayro-cmap Adobe CMaps use BSD-style permissive terms; hayro-interpret CGATS color data and hayro-jpeg2000 profile assets use CC0. Their original asset notices are preserved. Hayro upstream NOTICE (Apache PDFBox, pdf.js and png-derived code) is retained from commit 3f3825c3e50bb41ed6ec6c3f4b6007978bd13def. alloc-stdlib omitted its license from its crate; the BSD-3-Clause notice is retained from commit ae42d22078b98549e987d2f03d12df7b984fde47.

| Crate | Version | Declared license |
|---|---|---|
| ab_glyph_rasterizer | 0.1.10 | Apache-2.0 |
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| alloc-no-stdlib | 2.0.4 | BSD-3-Clause |
| alloc-stdlib | 0.2.4 | BSD-3-Clause |
| arrayvec | 0.7.8 | MIT OR Apache-2.0 |
| autocfg | 1.5.1 | Apache-2.0 OR MIT |
| bitflags | 2.13.2 | MIT OR Apache-2.0 |
| brotli | 8.0.4 | BSD-3-Clause AND MIT |
| brotli-decompressor | 5.0.3 | BSD-3-Clause/MIT |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT |
| bytemuck_derive | 1.12.1 | Zlib OR Apache-2.0 OR MIT |
| byteorder-lite | 0.1.0 | Unlicense OR MIT |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 |
| color | 0.3.3 | Apache-2.0 OR MIT |
| crc32fast | 1.5.4 | MIT OR Apache-2.0 |
| euclid | 0.22.14 | MIT OR Apache-2.0 |
| fastrand | 2.5.0 | Apache-2.0 OR MIT |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 |
| fearless_simd | 0.7.0 | Apache-2.0 OR MIT |
| fearless_simd | 1.2.0 | Apache-2.0 OR MIT |
| flate2 | 1.1.11 | MIT OR Apache-2.0 |
| foldhash | 0.2.0 | Zlib |
| font-types | 0.12.7 | MIT OR Apache-2.0 |
| glifo | 0.4.0 | Apache-2.0 OR MIT |
| guillotiere | 0.7.0 | MIT/Apache-2.0 |
| hashbrown | 0.17.1 | MIT OR Apache-2.0 |
| hayro | 0.9.0 | Apache-2.0 OR MIT |
| hayro-ccitt | 0.5.0 | Apache-2.0 OR MIT |
| hayro-cmap | 0.1.1 | Apache-2.0 OR MIT |
| hayro-font | 0.5.0 | Apache-2.0 OR MIT |
| hayro-interpret | 0.9.0 | Apache-2.0 OR MIT |
| hayro-jbig2 | 0.4.0 | Apache-2.0 OR MIT |
| hayro-jpeg2000 | 0.5.0 | Apache-2.0 OR MIT |
| hayro-postscript | 0.2.0 | Apache-2.0 OR MIT |
| hayro-syntax | 0.9.0 | Apache-2.0 OR MIT |
| image | 0.25.10 | MIT OR Apache-2.0 |
| kurbo | 0.13.1 | Apache-2.0 OR MIT |
| libc | 0.2.191 | MIT OR Apache-2.0 |
| linebender_resource_handle | 0.1.1 | Apache-2.0 OR MIT |
| log | 0.4.35 | MIT OR Apache-2.0 |
| memchr | 2.8.3 | Unlicense OR MIT |
| miniz_oxide | 0.8.9 | MIT OR Zlib OR Apache-2.0 |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| moxcms | 0.8.1 | BSD-3-Clause OR Apache-2.0 |
| num-traits | 0.2.19 | MIT OR Apache-2.0 |
| once_cell | 1.21.4 | MIT OR Apache-2.0 |
| peniko | 0.6.1 | Apache-2.0 OR MIT |
| phf | 0.13.1 | MIT |
| phf_generator | 0.13.1 | MIT |
| phf_macros | 0.13.1 | MIT |
| phf_shared | 0.13.1 | MIT |
| pic-scale | 0.7.12 | BSD-3-Clause OR Apache-2.0 |
| png | 0.18.1 | MIT OR Apache-2.0 |
| polycool | 0.4.0 | MIT OR Apache-2.0 |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 |
| pxfm | 0.1.30 | BSD-3-Clause OR Apache-2.0 |
| quote | 1.0.47 | MIT OR Apache-2.0 |
| read-fonts | 0.41.0 | MIT OR Apache-2.0 |
| read-fonts | 0.46.0 | MIT OR Apache-2.0 |
| rustc-hash | 2.1.3 | Apache-2.0 OR MIT |
| simd-adler32 | 0.3.10 | MIT |
| siphasher | 1.0.4 | MIT OR Apache-2.0 |
| skrifa | 0.44.0 | MIT OR Apache-2.0 |
| skrifa | 0.49.0 | MIT OR Apache-2.0 |
| smallvec | 1.16.5 | MIT OR Apache-2.0 |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 |
| syn | 2.0.119 | MIT OR Apache-2.0 |
| syn | 3.0.9 | MIT OR Apache-2.0 |
| synstructure | 0.14.0 | MIT |
| thiserror | 2.0.21 | MIT OR Apache-2.0 |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| vello_common | 0.3.0 | Apache-2.0 OR MIT |
| vello_cpu | 0.3.0 | Apache-2.0 OR MIT |
| windows-link | 0.2.1 | MIT OR Apache-2.0 |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 |
| yoke | 0.8.4 | Unicode-3.0 |
| yoke-derive | 0.8.4 | Unicode-3.0 |
| zerofrom | 0.1.8 | Unicode-3.0 |
| zerofrom-derive | 0.1.8 | Unicode-3.0 |
| zlib-rs | 0.6.8 | Zlib |
| zune-core | 0.5.3 | MIT OR Apache-2.0 OR Zlib |
| zune-jpeg | 0.5.15 | MIT OR Apache-2.0 OR Zlib |
