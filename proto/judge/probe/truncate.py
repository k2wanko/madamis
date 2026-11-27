import re
import sys

import numpy as np
from gguf import GGUFReader, GGUFValueType, GGUFWriter

PER_LAYER = 256
Q8_BLOCK_VALUES = 32
Q8_BLOCK_BYTES = 34
PER_LAYER_ARRAYS = {"gemma4.feed_forward_length", "gemma4.attention.sliding_window_pattern"}
SKIPPED = {"GGUF.version", "GGUF.tensor_count", "GGUF.kv_count", "general.architecture"}


def main():
    source, target, keep = sys.argv[1], sys.argv[2], int(sys.argv[3])
    reader = GGUFReader(source)
    total = int(reader.fields["gemma4.block_count"].contents())
    shared = int(reader.fields["gemma4.attention.shared_kv_layers"].contents())
    writer = GGUFWriter(target, "gemma4")
    for name, field in reader.fields.items():
        if name in SKIPPED:
            continue
        value = field.contents()
        kind = field.types[0]
        sub = field.types[-1] if kind == GGUFValueType.ARRAY else None
        if name == "gemma4.block_count":
            value = keep
        elif name == "gemma4.attention.shared_kv_layers":
            value = max(shared - (total - keep), 0)
        elif name in PER_LAYER_ARRAYS:
            value = value[:keep]
        writer.add_key_value(name, value, kind, sub_type=sub)
    for tensor in reader.tensors:
        block = re.match(r"blk\.(\d+)\.", tensor.name)
        if block and int(block.group(1)) >= keep:
            continue
        data = tensor.data
        if tensor.name == "per_layer_token_embd.weight":
            data = np.ascontiguousarray(data[:, : keep * PER_LAYER // Q8_BLOCK_VALUES * Q8_BLOCK_BYTES])
        elif tensor.name == "per_layer_model_proj.weight":
            data = np.ascontiguousarray(data[: keep * PER_LAYER])
        if not block:
            print(tensor.name, tensor.data.shape, "->", data.shape, data.dtype)
        writer.add_tensor(tensor.name, data, raw_dtype=tensor.tensor_type)
    writer.write_header_to_file()
    writer.write_kv_data_to_file()
    writer.write_tensors_to_file()
    writer.close()


if __name__ == "__main__":
    main()
