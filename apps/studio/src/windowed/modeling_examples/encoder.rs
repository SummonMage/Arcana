use std::{
    fs::{self, OpenOptions},
    io::Read,
    path::Path,
};

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

use anyhow::{ensure, Context, Result};
use burn::tensor::{activation, module, Device, Int, Tensor, TensorData};
use safetensors::{Dtype, SafeTensors};
use serde::Deserialize;
use tokenizers::{models::ModelWrapper, Tokenizer, TruncationParams};

const EMBEDDING_SIZE: usize = 384;
const MAX_TOKENS: usize = 256;
const CONFIG_LIMIT: u64 = 16 * 1024;
const TOKENIZER_LIMIT: u64 = 1024 * 1024;
const WEIGHTS_LIMIT: u64 = 100 * 1024 * 1024;

pub(super) struct Encoder {
    tokenizer: Tokenizer,
    model: MiniLm,
}

#[derive(Deserialize)]
struct Config {
    hidden_size: usize,
    num_hidden_layers: usize,
    num_attention_heads: usize,
    intermediate_size: usize,
    max_position_embeddings: usize,
    vocab_size: usize,
    type_vocab_size: usize,
    hidden_act: String,
    layer_norm_eps: f64,
    #[serde(default = "absolute_positions")]
    position_embedding_type: String,
    model_type: Option<String>,
}

fn absolute_positions() -> String {
    "absolute".into()
}

impl Encoder {
    pub(super) fn load(dir: &Path) -> Result<Self> {
        let config_path = dir.join("config.json");
        let config: Config = serde_json::from_slice(&read(&config_path, CONFIG_LIMIT)?)
            .with_context(|| format!("parsing {}", config_path.display()))?;
        ensure!(
            config.hidden_size == EMBEDDING_SIZE
                && config.num_hidden_layers == 6
                && config.num_attention_heads == 12
                && config.intermediate_size == 1536
                && config.max_position_embeddings == 512
                && config.vocab_size == 30_522
                && config.type_vocab_size == 2
                && config.hidden_act == "gelu"
                && config.position_embedding_type == "absolute"
                && config.layer_norm_eps.is_finite()
                && config.layer_norm_eps > 0.0,
            "unexpected MiniLM architecture in {}",
            config_path.display()
        );

        let tokenizer_path = dir.join("tokenizer.json");
        let mut tokenizer = Tokenizer::from_bytes(read(&tokenizer_path, TOKENIZER_LIMIT)?)
            .map_err(anyhow::Error::from_boxed)
            .with_context(|| format!("parsing {}", tokenizer_path.display()))?;
        configure_tokenizer(&mut tokenizer)
            .with_context(|| format!("configuring {}", tokenizer_path.display()))?;

        let weights_path = dir.join("model.safetensors");
        let buffer = read(&weights_path, WEIGHTS_LIMIT)?;
        let weights = SafeTensors::deserialize(&buffer)
            .with_context(|| format!("opening {}", weights_path.display()))?;
        let model = MiniLm::load(&weights, &config)
            .with_context(|| format!("loading MiniLM weights from {}", weights_path.display()))?;
        Ok(Self { tokenizer, model })
    }

    pub(super) fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let tokens = self
            .tokenizer
            .encode_fast(text.trim(), true)
            .map_err(anyhow::Error::from_boxed)
            .context("tokenizing MiniLM input")?;
        let len = tokens.len();
        ensure!(
            (1..=MAX_TOKENS).contains(&len) && tokens.get_attention_mask().iter().all(|&m| m == 1),
            "expected an unpadded MiniLM token sequence of at most {MAX_TOKENS} tokens"
        );

        let hidden = self
            .model
            .forward(tokens.get_ids(), tokens.get_type_ids())?;
        // No padding: pool every token, including CLS and SEP.
        let mut embedding = hidden
            .mean_dim(1)
            .into_data()
            .try_into_vec::<f32>()
            .context("reading MiniLM embedding")?;
        normalize(&mut embedding)?;
        Ok(embedding)
    }
}

struct MiniLm {
    device: Device,
    word_embeddings: Tensor<2>,
    token_type_embeddings: Tensor<2>,
    position_embeddings: Tensor<2>,
    embedding_norm: LayerNorm,
    layers: Vec<EncoderLayer>,
    heads: usize,
}

impl MiniLm {
    fn load(weights: &SafeTensors<'_>, config: &Config) -> Result<Self> {
        let device = Device::flex();
        let load = |prefix: &str| {
            let weights = Weights {
                tensors: weights,
                prefix,
                device: &device,
            };
            let hidden = config.hidden_size;
            Ok(Self {
                device: device.clone(),
                word_embeddings: weights.get(
                    "embeddings.word_embeddings.weight",
                    [config.vocab_size, hidden],
                )?,
                token_type_embeddings: weights.get(
                    "embeddings.token_type_embeddings.weight",
                    [config.type_vocab_size, hidden],
                )?,
                position_embeddings: weights.get(
                    "embeddings.position_embeddings.weight",
                    [config.max_position_embeddings, hidden],
                )?,
                embedding_norm: LayerNorm::load(&weights, "embeddings.LayerNorm", config)?,
                layers: (0..config.num_hidden_layers)
                    .map(|i| EncoderLayer::load(&weights, &format!("encoder.layer.{i}"), config))
                    .collect::<Result<_>>()?,
                heads: config.num_attention_heads,
            })
        };

        match load("") {
            Ok(model) => Ok(model),
            Err(error) => match &config.model_type {
                Some(model_type) => load(&format!("{model_type}.")).or(Err(error)),
                None => Err(error),
            },
        }
    }

    fn forward(&self, ids: &[u32], types: &[u32]) -> Result<Tensor<3>> {
        let len = ids.len();
        let index_tensor = |ids: &[u32], size: usize| -> Result<Tensor<2, Int>> {
            ensure!(
                ids.len() == len && ids.iter().all(|&id| (id as usize) < size),
                "MiniLM tokenizer emitted invalid embedding indices"
            );
            let values: Vec<i32> = ids.iter().map(|&id| id as i32).collect();
            Ok(Tensor::from_data(
                TensorData::new(values, [1, len]),
                &self.device,
            ))
        };
        let ids = index_tensor(ids, self.word_embeddings.dims()[0])?;
        let types = index_tensor(types, self.token_type_embeddings.dims()[0])?;
        let positions = Tensor::<1, Int>::arange(0..len as i64, &self.device).reshape([1, len]);
        let mut hidden = self.embedding_norm.forward(
            module::embedding(self.word_embeddings.clone(), ids)
                + module::embedding(self.token_type_embeddings.clone(), types)
                + module::embedding(self.position_embeddings.clone(), positions),
        );
        for layer in &self.layers {
            hidden = layer.forward(hidden, self.heads);
        }
        Ok(hidden)
    }
}

struct Weights<'a> {
    tensors: &'a SafeTensors<'a>,
    prefix: &'a str,
    device: &'a Device,
}

impl Weights<'_> {
    fn get<const D: usize>(&self, name: &str, shape: [usize; D]) -> Result<Tensor<D>> {
        let name = format!("{}{name}", self.prefix);
        let tensor = self
            .tensors
            .tensor(&name)
            .with_context(|| format!("reading {name}"))?;
        ensure!(
            tensor.dtype() == Dtype::F32 && tensor.shape() == shape,
            "expected F32 {name} with shape {shape:?}, got {:?} {:?}",
            tensor.dtype(),
            tensor.shape(),
        );
        let values: Vec<f32> = tensor
            .data()
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        Ok(Tensor::from_data(
            TensorData::new(values, shape),
            self.device,
        ))
    }
}

struct Linear {
    weight: Tensor<2>,
    bias: Tensor<1>,
}

impl Linear {
    fn load(weights: &Weights<'_>, name: &str, input: usize, output: usize) -> Result<Self> {
        Ok(Self {
            // Convert PyTorch [out, in] weights to Burn's [in, out] layout.
            weight: weights
                .get(&format!("{name}.weight"), [output, input])?
                .transpose(),
            bias: weights.get(&format!("{name}.bias"), [output])?,
        })
    }

    fn forward(&self, input: Tensor<3>) -> Tensor<3> {
        module::linear(input, self.weight.clone(), Some(self.bias.clone()))
    }
}

struct LayerNorm {
    weight: Tensor<1>,
    bias: Tensor<1>,
    eps: f64,
}

impl LayerNorm {
    fn load(weights: &Weights<'_>, name: &str, config: &Config) -> Result<Self> {
        Ok(Self {
            weight: weights.get(&format!("{name}.weight"), [config.hidden_size])?,
            bias: weights.get(&format!("{name}.bias"), [config.hidden_size])?,
            eps: config.layer_norm_eps,
        })
    }

    fn forward(&self, input: Tensor<3>) -> Tensor<3> {
        module::layer_norm(
            input,
            self.weight.clone(),
            Some(self.bias.clone()),
            self.eps,
        )
    }
}

struct EncoderLayer {
    query: Linear,
    key: Linear,
    value: Linear,
    attention_output: Linear,
    attention_norm: LayerNorm,
    intermediate: Linear,
    output: Linear,
    output_norm: LayerNorm,
}

impl EncoderLayer {
    fn load(weights: &Weights<'_>, name: &str, config: &Config) -> Result<Self> {
        let hidden = config.hidden_size;
        let intermediate = config.intermediate_size;
        let linear = |suffix, input, output| {
            Linear::load(weights, &format!("{name}.{suffix}"), input, output)
        };
        let norm = |suffix| LayerNorm::load(weights, &format!("{name}.{suffix}"), config);
        Ok(Self {
            query: linear("attention.self.query", hidden, hidden)?,
            key: linear("attention.self.key", hidden, hidden)?,
            value: linear("attention.self.value", hidden, hidden)?,
            attention_output: linear("attention.output.dense", hidden, hidden)?,
            attention_norm: norm("attention.output.LayerNorm")?,
            intermediate: linear("intermediate.dense", hidden, intermediate)?,
            output: linear("output.dense", intermediate, hidden)?,
            output_norm: norm("output.LayerNorm")?,
        })
    }

    fn forward(&self, hidden: Tensor<3>, heads: usize) -> Tensor<3> {
        let [batch, len, width] = hidden.dims();
        let head_width = width / heads;
        let split_heads = |tensor: Tensor<3>| {
            tensor
                .reshape([batch, len, heads, head_width])
                .swap_dims(1, 2)
        };
        let query = split_heads(self.query.forward(hidden.clone()));
        let key = split_heads(self.key.forward(hidden.clone()));
        let value = split_heads(self.value.forward(hidden.clone()));
        // The input is unpadded, so the additive BERT attention mask is all zeros.
        let scores = query.matmul(key.swap_dims(2, 3)) / (head_width as f32).sqrt();
        let attended = activation::softmax(scores, 3)
            .matmul(value)
            .swap_dims(1, 2)
            .reshape([batch, len, width]);
        let hidden = self
            .attention_norm
            .forward(self.attention_output.forward(attended) + hidden);
        let intermediate = activation::gelu(self.intermediate.forward(hidden.clone()));
        self.output_norm
            .forward(self.output.forward(intermediate) + hidden)
    }
}

fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
        let metadata = fs::metadata(path)?;
        ensure!(metadata.is_file(), "not a regular file");
        ensure!(metadata.len() <= limit, "file exceeds {limit} bytes");
        let mut options = OpenOptions::new();
        options.read(true);
        // Do not block if the path is replaced by a FIFO between metadata and open.
        #[cfg(unix)]
        options.custom_flags(libc::O_NONBLOCK);
        let file = options.open(path)?;
        let metadata = file.metadata()?;
        ensure!(metadata.is_file(), "not a regular file");
        ensure!(metadata.len() <= limit, "file exceeds {limit} bytes");
        let mut bytes = Vec::with_capacity(metadata.len() as usize + 1);
        file.take(limit + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= limit, "file exceeds {limit} bytes");
        Ok(bytes)
    }

    read_bounded(path, limit).with_context(|| format!("reading {}", path.display()))
}

fn configure_tokenizer(tokenizer: &mut Tokenizer) -> Result<()> {
    ensure!(
        matches!(tokenizer.get_model(), ModelWrapper::WordPiece(_)),
        "expected a WordPiece tokenizer"
    );
    tokenizer.with_padding(None);
    tokenizer
        .with_truncation(Some(TruncationParams {
            max_length: MAX_TOKENS,
            ..Default::default()
        }))
        .map_err(anyhow::Error::from_boxed)?;
    Ok(())
}

fn normalize(embedding: &mut [f32]) -> Result<()> {
    ensure!(
        embedding.len() == EMBEDDING_SIZE,
        "expected {EMBEDDING_SIZE} MiniLM embedding dimensions, got {}",
        embedding.len()
    );
    let norm_squared: f64 = embedding
        .iter()
        .map(|&value| f64::from(value).powi(2))
        .sum();
    ensure!(
        norm_squared.is_finite() && norm_squared > 0.0,
        "MiniLM embedding has a non-finite or zero norm"
    );
    let inv_norm = norm_squared.sqrt().recip();
    for value in embedding {
        *value = (f64::from(*value) * inv_norm) as f32;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use safetensors::tensor::{serialize, TensorView};
    use tokenizers::{
        models::wordpiece::WordPiece, pre_tokenizers::bert::BertPreTokenizer,
        processors::bert::BertProcessing, PaddingParams, PaddingStrategy,
    };

    #[test]
    fn truncation_includes_special_tokens_and_does_not_pad() -> Result<()> {
        let wordpiece: WordPiece = serde_json::from_str(
            r###"{"type":"WordPiece","unk_token":"[UNK]","continuing_subword_prefix":"##",
                "max_input_chars_per_word":100,"vocab":{"[UNK]":0,"[CLS]":1,"[SEP]":2,"word":3}}"###,
        )?;
        let mut tokenizer = Tokenizer::new(wordpiece);
        tokenizer.with_pre_tokenizer(Some(BertPreTokenizer));
        tokenizer.with_post_processor(Some(BertProcessing::new(
            ("[SEP]".into(), 2),
            ("[CLS]".into(), 1),
        )));
        tokenizer.with_padding(Some(PaddingParams {
            strategy: PaddingStrategy::Fixed(128),
            ..Default::default()
        }));
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: 128,
                ..Default::default()
            }))
            .map_err(anyhow::Error::from_boxed)?;
        configure_tokenizer(&mut tokenizer)?;

        let encode = |text| {
            tokenizer
                .encode_fast(text, true)
                .map_err(anyhow::Error::from_boxed)
        };
        assert_eq!(encode("word")?.get_ids(), &[1, 3, 2]);
        assert_eq!(encode("")?.get_ids(), &[1, 2]);
        let long_text = "word ".repeat(300);
        let long = encode(&long_text)?;
        assert_eq!(long.len(), MAX_TOKENS);
        assert_eq!(long.get_ids().first(), Some(&1));
        assert_eq!(long.get_ids().last(), Some(&2));
        assert!(long.get_attention_mask().iter().all(|&m| m == 1));
        Ok(())
    }

    #[test]
    fn linear_reads_pytorch_weights_in_output_input_order() -> Result<()> {
        let bytes = |values: &[f32]| {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>()
        };
        let weight = bytes(&[1., 2., 3., 4., 5., 6.]);
        let bias = bytes(&[1., -1.]);
        let checkpoint = serialize(
            [
                (
                    "dense.weight",
                    TensorView::new(Dtype::F32, vec![2, 3], &weight)?,
                ),
                ("dense.bias", TensorView::new(Dtype::F32, vec![2], &bias)?),
            ],
            None,
        )?;
        let tensors = SafeTensors::deserialize(&checkpoint)?;
        let device = Device::flex();
        let weights = Weights {
            tensors: &tensors,
            prefix: "",
            device: &device,
        };
        let layer = Linear::load(&weights, "dense", 3, 2)?;
        let input = Tensor::from_data(TensorData::new(vec![1_f32, 10., 100.], [1, 1, 3]), &device);
        assert_eq!(
            layer.forward(input).into_data().try_into_vec::<f32>()?,
            [322., 653.]
        );
        Ok(())
    }

    #[test]
    fn normalization_preserves_direction() -> Result<()> {
        let mut embedding = [0.0; EMBEDDING_SIZE];
        embedding[..2].copy_from_slice(&[3.0, -4.0]);
        normalize(&mut embedding)?;
        assert_eq!(embedding[0], 0.6);
        assert_eq!(embedding[1], -0.8);
        assert!(embedding[2..].iter().all(|&value| value == 0.0));
        Ok(())
    }

    #[test]
    fn rejects_invalid_embeddings() {
        assert!(normalize(&mut [1.0]).is_err());
        assert!(normalize(&mut [0.0; EMBEDDING_SIZE]).is_err());
        assert!(normalize(&mut [f32::NAN; EMBEDDING_SIZE]).is_err());
        assert!(normalize(&mut [f32::INFINITY; EMBEDDING_SIZE]).is_err());
    }

    #[test]
    fn checkpoint_reads_require_bounded_regular_files() -> Result<()> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let manifest = dir.join("Cargo.toml");
        assert!(read(dir, CONFIG_LIMIT).is_err());
        assert!(read(&manifest, 1).is_err());
        assert_eq!(read(&manifest, TOKENIZER_LIMIT)?, fs::read(&manifest)?);
        Ok(())
    }
}
