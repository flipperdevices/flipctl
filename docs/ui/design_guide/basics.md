# Basics

FlipCTL user interfaces share the same assets, components and rules for the GUI in Flipper One and FlipCTL Control Board.

***

## Rules

1. FlipCTL is intended for pixel-perfect UIs, without scaling.
2. Sizes and positions are always integer px, such as `10px`, not `10.5px`.
3. When something is scrolled or centered, its position is rounded down to an integer px. Its size does not change.
4. Never use non-pixel fonts, and never scale a font to a size that is not a multiple of its size in [Typography](typography.md).

***

## Common properties

Every component on the screen has these properties. Most of them are inherited from Slint's own components.

| Property | Type | Default | Description |
| --- | --- | --- | --- |
| **x**, **y** | length | None, required | Position of the component's anchor in the parent, in integer px. Counts from the top left corner of the parent. Without them, Slint centers the component in its parent and may put it on a half pixel. |
| **anchor** | enum | top-left | The point of the component placed at x, y: `top-left`, `top-center`, `top-right`, `center-left`, `center`, `center-right`, `bottom-left`, `bottom-center`, `bottom-right`. What is inside the component still counts from its own top left corner. |
| **width**, **height** | length | Component-defined | Integer px. If not provided, the component takes the size from its Size block. |
| **visible** | bool | true | `false` hides the component with what is inside. It keeps its place and its values. |

***

## Property types

Each property has a type, written in the code: `in property <length> width;`.

| Type | What to write | Example |
| --- | --- | --- |
| `length` | An integer with `px` | `width: 40px;` |
| `int` | An integer, no unit | `battery: 80;` |
| `percent` | A number with `%` | `fill-opacity: 50%;` |
| `bool` | `true` or `false` | `pressed: true;` |
| `color` | Shades of grey as `#RRGGBB`, or `transparent`. See [Colors](#colors) | `fill: #cccccc;` |
| `string` | Text in quotes | `label: "Save";` |
| `image` | A picture from a file | `icon: @image-url("rec_7px.png");` |
| A name, such as `Anchor` | One of its values, after the name and a dot | `anchor: Anchor.center;` |

***

## Screen

| Parameter | Value |
| --- | --- |
| Resolution | 256 x 144 px |
| Aspect ratio | 16:9 |
| Frame rate | Up to 60 frames per second |

***

## Colors

The screen is greyscale and shows 64 shades, from black to white.

In the code a shade is written as `#RRGGBB` with three equal parts. `#000000` is black, `#999999` is grey, `#ffffff` is white. If the parts differ, for example `#ff8200`, the screen still shows grey, not the color.

***

## Framework

The UI is made with [Slint](https://slint.dev/), a toolkit for building user interfaces. It uses two languages:

- **Slint** describes how things look. It sets:
  - Shapes: fills, strokes, lines, rounded corners.
  - Colors.
  - Text format: font, size, alignment. The text itself comes from Rust.
  - Positions of icons and text, and the gaps between them.
  - Variants of a component, chosen when it is placed.
  - States: how a component looks when it is pressed, selected, enabled or disabled.
- **Rust** does the work behind the screen:
  - Reads the state of the device: battery, temperature, Wi-Fi, Ethernet, modem.
  - Receives button press and release events.
  - Opens and closes screens, menus and popups.
  - Prepares lists, for example the Wi-Fi networks, and counts where each row stands.
  - Changes settings: connects to Wi-Fi, sets the volume and brightness.
  - Starts and closes apps.
  - Sends the finished picture to the screen.

Rust gives values to a component through its properties, and the component draws them. For example, `pressed: true` makes a button draw its pressed state.

***

## How it works

When FlipCTL is built, the `.slint` files are compiled into the program. The device does not read them.

This is how a picture gets to the screen:

<!-- steps -->
1. Something changes. For example, a button is pressed or the battery level drops.
2. Rust changes a property of a component.
3. Slint redraws the frame.
4. FlipCTL passes the frame to Linux.
5. Linux passes the frame to the MCU.
6. The MCU draws it on the screen over SPI.

The pictures in this guide are drawn by the same Slint renderer, then enlarged to make the pixels easy to see.
