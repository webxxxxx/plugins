# OCR — third-party notices

This package contains code and model files from separate projects.

## oar-ocr

The Rust OCR pipeline is provided by [oar-ocr](https://github.com/GreatV/oar-ocr),
licensed under Apache-2.0.

## ONNX Runtime

The package ships the ONNX Runtime shared library downloaded by the `ort`
crate. ONNX Runtime is Copyright (c) Microsoft Corporation and is licensed
under the MIT License.

## Indra OCR models

The model files in `payload/models/indra-ocr/` come from
[datalab-to/indra-ocr](https://huggingface.co/datalab-to/indra-ocr), tag
`v1.1.0`. The Indra OCR **code** is Apache-2.0, but the model weights are
licensed under the **modified OpenRAIL-M** license in
`payload/licenses/INDRA-MODEL-LICENSE`. The weights are not covered by the
Apache-2.0 license. Review that file before commercial use.
