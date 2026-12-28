# How smooth is a recording?

Measures a video recording made by Splice's own recorder on Windows, without the app and without anyone's real screen.

1. Open `pattern.html` in a browser, full screen for a whole display or in a window for a region. Every frame it draws carries its number and time as a row of black and white blocks.
2. Record it through the recorder, here a 20 second recording at 60 fps of the display at 0,0:

   ```sh
   SPLICE_MEASURE="60;0,0,0,0;20;C:/some/empty/folder" cargo test --release --locked measure_a_recording -- --ignored --nocapture
   ```

   The parts are the frame rate, the area as `x,y,width,height` in pixels of the whole desktop (a width of 0 means the display at x,y), the seconds, and the folder the project goes to. The test prints the project's folder and writes `stats.json` there: what each stage of the recorder offered, copied, discarded and wrote.
3. Count what a person would see:

   ```sh
   bun scripts/smoothness/measure.js "<the project's folder>/screen.mp4"
   ```

Three more things can be measured, with a fifth part in `SPLICE_MEASURE`:

- `;pointer` moves a magenta square across the area in place of the mouse pointer. Record `still.html`, a screen that does not change, and read it with `measure.js <video> --pointer`.
- `;both` moves a cyan square along the foot of the area while the pattern moves, as a mouse does over a video. Read it as in step 3: a pointer that moves must not cost a picture.
- `;window` records the pattern's own window, the way **Capture › a window** does.

Measure each display that has a refresh rate of its own: a display beside a faster one is given times on the faster one's clock. The pattern says how fast it was drawn, and that is not always the display's rate: open it again until it is.

Record only these pages: the area must lie wholly inside the page's window, and that window above every other. An area that reaches past it records whatever else is on the screen. Use a quiet computer, note its load, and repeat a number that looks odd.
