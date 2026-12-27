# PaddleOCR models (optional, not committed)

A second text engine for macro text steps: many scripts (Chinese, Japanese, Latin with accents…) and stylised fonts, and a confidence for every line. ADBoard runs the models itself; no Python or other program is needed.

- `detection.onnx` and `detection.yml`
- `recognition.onnx` and `recognition.yml` (the characters it knows are in the `.yml`)

Populated by:

```bash
make fetch-paddle-ocr          # Windows: scripts\fetch-deps.ps1 -PaddleOcr
```

Then choose **PaddleOCR** in **Settings → Text reading**. To keep the models elsewhere, set `ADBOARD_PADDLE_MODELS` to their folder.

The files are PP-OCRv6 small from [PaddlePaddle](https://huggingface.co/PaddlePaddle) (Apache-2.0), 31 MB. For a script they do not know (Korean, Cyrillic, Arabic, Thai…) replace the two `recognition` files with `inference.onnx` and `inference.yml` of another PP-OCR recognition model from there, such as `korean_PP-OCRv5_mobile_rec_onnx`. Do **not** commit them.
