RustYT Downloader includes these programs as separate files. None is
modified; on Mac, QuickJS-ng is compiled from its published source.

yt-dlp        reads sites and downloads       public domain (yt-dlp.txt)
              https://github.com/yt-dlp/yt-dlp
              The licences of the Python parts inside it are in
              engine/yt-dlp, in _internal and THIRD_PARTY_LICENSES.txt.

FFmpeg 8.1    joins and converts files
              On Mac: GPL 3 (GPL-3.0.txt), built by
              https://ffmpeg.martin-riedl.de
              On Windows and Linux: LGPL 3 (LGPL-3.0.txt), built by
              https://github.com/BtbN/FFmpeg-Builds
              Source code: https://ffmpeg.org/releases and the pages above.

QuickJS-ng    runs scripts for yt-dlp         MIT (QuickJS-ng.txt)
              https://github.com/quickjs-ng/quickjs

ONNX Runtime  takes songs apart               MIT (ONNX-Runtime.txt)
              https://github.com/microsoft/onnxruntime
              With its WebGPU plug-in for graphics chips. The parts inside
              both are listed in ONNX-Runtime-third-party.txt.

Visual C++    needed by ONNX Runtime on       Microsoft's redistributable
runtime       Windows                         files, unchanged

Lucide        the icons                       ISC (Lucide.txt)
              https://lucide.dev

Models for taking songs apart are not included. The app downloads them from
Hugging Face when they are first used. Their pages state the MIT licence:

HTDemucs, HTDemucs FT   by Meta (Rouard, Massa, Defossez)
              https://github.com/facebookresearch/demucs
              ONNX files: https://huggingface.co/StemSplitio
Mel-Band RoFormer       by Kimberley Jensen
              https://huggingface.co/KimberleyJSN/melbandroformer
              ONNX file: https://huggingface.co/audiojs/mel-roformer

The app itself is built with Tauri, Svelte and other libraries under the MIT
and Apache 2.0 licences.
