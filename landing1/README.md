# Busy Bots heroes

Open the [helmet](index.html) or [F1 car](car/index.html) page directly, or serve both from the repository root.

```sh
python3 -m http.server 8000 --bind 127.0.0.1 --directory ./landing1
```

Visit [the helmet page](http://127.0.0.1:8000/) or [the car page](http://127.0.0.1:8000/car/). Both fit one viewport. All artwork and rendering code load locally. The Sakhir link opens the reference site's calendar.

## Car

The base image is an AI-assisted cutout of the supplied office photo. The reveal shows the same man in a generated yellow No. 27 car. [The car scene](car/scene.js) copies the office face and hair into the cockpit at the same coordinates and scale. Pointer motion affects the contours and reveal mask only. The mask hides the desk even in gaps between the wheels. [Car geometry](car/geometry.js) traces the wings, tires, suspension, body and cockpit for the wireframe scan.

## Helmet

The portrait is an AI-enhanced cutout of the supplied photograph. The helmet uses the supplied carbon-fiber Busy Bots artwork. The race label is static. The portrait and helmet are embedded WebP textures so local file access works without a server.

## Interaction on both pages

- Move the mouse or swipe. A fast pass reveals a curling strip of the car or helmet. Stop moving and the strip dissipates.
- Hover over the lower half of the race badge for a full reveal. The curved wipe takes 1.5 seconds to open and one second to retract. Click to keep it open, or use the lock button on touch screens.
- Use the top-right menu to switch the reveal, wireframe or motion on and off. Escape closes the menu or releases the lock.
- The system setting for reduced motion starts the scene still. The reveal can still be toggled. Without WebGL 2, the page switches between static images.

## How the layers work

[renderer.js](renderer.js) samples a slowly changing 3D simplex noise field. A second, slower noise sample bends the contours. Pointer speed displaces the field near the pointer, with a weaker displacement in the opposite direction farther out. When the pointer stops, the displacement settles while the lines continue to drift.

[fluid.js](fluid.js) tracks velocity on a grid at 60 simulation steps per second. It transports the previous flow, adds the latest pointer impulse and applies four pressure iterations. The renderer smooths and thresholds the resulting field. A single mask reveals the helmet over the portrait and switches the background from contour lines to alternating pale fills along the same stroke.

[geometry.js](geometry.js) gives the face shallow depth for a subtle turn. The head and beard move together. The motion fades across the neck to keep the collar and jacket still. If you replace the portrait, align the jaw curve in [scene.js](scene.js) with the new chin.

The helmet has a separate triangulated shell with visor edges, vents and hardware. A one-second scan travels down the shell. The leading edge appears sharply and the lines fade behind it. The scan runs independently of the fluid mask.

[hero.js](hero.js) controls the timing. After two seconds without movement, a virtual pointer makes two looping passes down in 2.5 seconds, rests for 1.5 seconds, traces back up in 2.5 seconds and rests for three seconds. Real input takes over immediately.

The simplex noise shader is adapted from [Ashima Arts](https://github.com/ashima/webgl-noise) under the [MIT license](assets/simplex-LICENSE.txt).
