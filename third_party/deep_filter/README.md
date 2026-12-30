# deep_filter

[DeepFilterNet](https://github.com/Rikorose/DeepFilterNet) 0.5.6，作者 Hendrik Schröter，MIT 或 Apache 2.0 许可。

只保留实时降噪需要的 `lib.rs`、`tract.rs` 和 DeepFilterNet3 模型，因为原仓库有 166 MB，直接依赖会拖慢每次全新构建。改动：

- 加载模型（`DfModels`）和运行（`DfTract`）分开，多次运行共用一份模型。
- 去掉训练、命令行、C 接口，以及从文件加载模型的代码。
- tract 从 0.19 换成 0.23。输出和原来相差不到 -110 dB，也就是只有舍入误差。
