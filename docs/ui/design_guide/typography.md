# Typography

FlipCTL mostly uses text as the main part of the UI. Follow these guides to keep text readable and to create an information hierarchy.

***

## Size

**FlipCTL fonts are used at 16 px, or at a multiple of it: 32 px, 48 px.** The fonts are drawn on a 16 px grid, which keeps every pixel black or white. At any other size, 24 px for example, the letters get grey pixels, which blur their edges.

At 32 px a letter is twice as big, every pixel of it becomes 2 x 2. To make a text bigger by less than that, or smaller, take another font.

***

## The fonts

| Font | File |
| --- | --- |
| Born2bSportyV2 | [Born2bSportyV2-FlipCTL.ttf](../../../third_party/flipctl-fonts/Born2bSportyV2-FlipCTL/Born2bSportyV2-FlipCTL.ttf) |
| Busy9px | [Busy9px-FlipCTL.ttf](../../../third_party/flipctl-fonts/Busy9px-FlipCTL/Busy9px-FlipCTL.ttf) |
| helvb08 | [helvb08-FlipCTL.ttf](../../../third_party/flipctl-fonts/helvb08-FlipCTL/helvb08-FlipCTL.ttf) |
| HaxrCorp 4090 | [HaxrCorp4090-FlipCTL.ttf](../../../third_party/flipctl-fonts/HaxrCorp4090-FlipCTL/HaxrCorp4090-FlipCTL.ttf) |

The original fonts, with their licenses, are stored in the [flipctl-fonts](https://github.com/flipperdevices/flipctl-fonts) repository and connected as a submodule in `ui/fonts/`.

<!-- render component Text -->
![Text](../renders/text.png)

***

## Rules

1. Use only pixel-perfect fonts, at their native size or a multiple of it.
2. Use them through the [Text](../../../ui/components/core/text.slint) component. It sets the font, the size and the color. Don't use Slint's native text components.
3. If a text does not fit, it is truncated in the middle with three dots, such as `Flipper...ce_5G`. The start and the end stay, so two long names still differ. Slint cannot do it, so truncate the string in Rust before it goes into the `text` property.
4. Outside this page and the Text component, name a font by its use and weight, such as Body regular, not by its name. Bold and Regular are easier to tell apart than HaxrCorp 4090 and helvb08.
5. Use only these glyphs. Every font has them all. Another character, such as an emoji, draws as a box or not at all.

   <!-- glyph set -->
   ```
   ABCDEFGHIJKLMNOPQRSTUVWXYZ
   abcdefghijklmnopqrstuvwxyz
   0123456789 ⁰¹²³⁴⁵⁶⁷⁸⁹ ₀₁₂₃₄₅₆₇₈₉ ½¼¾
   °℃℉µΩ™©®§′″№ +±×÷=≠<>≤≥≈ →←↑↓ √∞∆π·^
   .,;:!?()[]{}'"`“”‘’–—-…|/\&%$#@~_*
   ```

   ### Heading bold, Born2bSportyV2

   <!-- render glyphs Born2bSportyV2 -->
   ![Born2bSportyV2](../renders/glyphs_born2bsportyv2.png)

   ### Heading regular, Busy9px

   <!-- render glyphs Busy9px -->
   ![Busy9px](../renders/glyphs_busy9px.png)

   ### Body bold, helvb08

   <!-- render glyphs helvb08 -->
   ![helvb08](../renders/glyphs_helvb08.png)

   ### Body regular, HaxrCorp 4090

   <!-- render glyphs HaxrCorp4090 -->
   ![HaxrCorp4090](../renders/glyphs_haxrcorp4090.png)
