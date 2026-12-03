"""Append ArgMax / ReduceMax nodes to the PP-OCR recognition model.

The recognition model ends with a softmax over 18710 character classes for every time step. The
greedy CTC decode only needs the best class and its probability per step, so doing the reduction
inside the graph (on the GPU when the CUDA provider runs it) cuts the output that has to be copied
back from [N, T, 18710] floats to [N, T] indices + [N, T] floats. The Rust OCR picks the variant up
automatically when `PP-OCRv6_rec_small.argmax.onnx` sits next to the original model.

Usage:
  python tools/make_argmax_model.py [src.onnx] [dst.onnx]
"""
from __future__ import annotations

import sys
from pathlib import Path

import onnx
from onnx import TensorProto, helper


def main(src: Path, dst: Path) -> None:
    m = onnx.load(str(src))
    g = m.graph
    out = g.output[0]
    opset = max(o.version for o in m.opset_import if o.domain in ("", "ai.onnx"))
    argmax = helper.make_node("ArgMax", [out.name], ["argmax"], axis=2, keepdims=0)
    if opset >= 18:
        g.initializer.append(helper.make_tensor("reduce_axes", TensorProto.INT64, [1], [2]))
        rmax = helper.make_node("ReduceMax", [out.name, "reduce_axes"], ["maxprob"], keepdims=0)
    else:
        rmax = helper.make_node("ReduceMax", [out.name], ["maxprob"], axes=[2], keepdims=0)
    g.node.extend([argmax, rmax])
    del g.output[:]
    g.output.extend([
        helper.make_tensor_value_info("argmax", TensorProto.INT64, ["N", "T"]),
        helper.make_tensor_value_info("maxprob", TensorProto.FLOAT, ["N", "T"]),
    ])
    onnx.checker.check_model(m)
    onnx.save(m, str(dst))
    print(f"{dst} (opset {opset}): outputs argmax[N,T] int64, maxprob[N,T] float")


if __name__ == "__main__":
    if any(a in ("-h", "--help") for a in sys.argv[1:]) or len(sys.argv) > 3:
        print(__doc__.strip())
        sys.exit(0)
    src = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("data/models/PP-OCRv6_rec_small.onnx")
    dst = Path(sys.argv[2]) if len(sys.argv) > 2 else src.with_name("PP-OCRv6_rec_small.argmax.onnx")
    main(src, dst)
