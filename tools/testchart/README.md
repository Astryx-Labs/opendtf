# Test chart

`testchart.rs` draws the OpenDTF test chart (the download on opendtf.dev):
an sRGB PNG, 8 × 10 in at 360 ppi, on a transparent page (only the marks
print; the white square is the deliberate white-ink patch), made entirely
in code (no photos, no fonts), byte-identical on every run.

    cargo run --release -p opendtf-rip --example testchart -- opendtf-test-chart-v1.png [preview.png]

The optional second file is a preview over a gray checkerboard.

Bump `VERSION` when the content changes, so printed charts can be told apart.
