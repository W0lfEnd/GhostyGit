"""Save Push screenshots at their original size for visual comparison."""

from pathlib import Path
import json
from PIL import Image, ImageChops, ImageDraw, ImageStat

root = Path(__file__).resolve().parent.parent
artifacts = root / "artifacts"
output = artifacts / "comparisons"
output.mkdir(exist_ok=True)
for name, source, implementation in [
    ("push", "reference-push.png", "push-smoke/01-outgoing.png"),
    ("push-target", "reference-push-edit-target.png", "push-target-smoke/01-target-editor.png"),
    ("define-remote-error", "reference-define-remote-invalid.png", "push-target-smoke/06-empty-url.png"),
    ("force-confirm", "reference-force-confirm.png", "force-push-smoke/02-confirmation.png"),
    ("force-menu", "reference-force-menu-enabled.png", "force-push-smoke/01-enabled-menu.png"),
    ("force-menu-disabled", "reference-force-menu.png", "force-push-smoke/05-protected-menu.png"),
]:
    reference = Image.open(artifacts / source).convert("RGB")
    actual = Image.open(artifacts / implementation).convert("RGB")
    if reference.size != actual.size:
        raise SystemExit(f"The {name} screenshots have different dimensions.")
    width, height = reference.size
    comparison = Image.new("RGB", (width * 2, height + 32), "#26282c")
    labels = ImageDraw.Draw(comparison)
    labels.text((12, 8), "Rebased 1.1.24", fill="#bcbec4")
    labels.text((width + 12, 8), "Rust + GPUI", fill="#bcbec4")
    comparison.paste(reference, (0, 32))
    comparison.paste(actual, (width, 32))
    comparison.save(output / f"{name}.png")
    difference = ImageChops.difference(reference, actual)
    difference.save(output / f"{name}-difference.png")
    red, green, blue = difference.split()
    histogram = ImageChops.lighter(ImageChops.lighter(red, green), blue).histogram()
    metrics = {
        "dimensions": [width, height],
        "mean_absolute_channel_difference": round(sum(ImageStat.Stat(difference).mean) / 3, 4),
        "pixels_above_channel_difference_16_percent": round(sum(histogram[17:]) / (width * height) * 100, 4),
        "result": "differences_remain",
    }
    (output / f"{name}-metrics.json").write_text(json.dumps(metrics, indent=2), encoding="utf-8")
    print(json.dumps({"comparison": name, **metrics}))
