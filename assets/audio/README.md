# 台球接触声

这九个文件由 [synthesize.py](../../tools/audio_qa/synthesize.py) 生成。本轮根据[乔氏中式台球比赛的出杆、碰球与进袋测量](../../docs/audio-review/README.md)调整了 `cue`、`ball` 和 `lining`。合成器用压力脉冲、杆身阻尼振动、频带包络、短反射和固定种子噪声生成波形，不读取录音。资源中没有素材库采样、比赛原声、解说或观众声。

| 文件 | 触发条件 |
| --- | --- |
| `cue.pcm` | 皮头压缩回弹时的短响和随后衰减的杆身振动 |
| `ball.pcm` | 两颗球接触，包含经台呢反射的短促余音 |
| `cushion.pcm` | 撞直库 |
| `cloth.pcm` | 小角度擦库 |
| `jaw.pcm` | 撞袋肩圆弧 |
| `lip.pcm` | 碰袋口边缘 |
| `bed.pcm` | 跳起后落台或落在库顶，滤除轻微离台 |
| `lining.pcm` | 越过袋口后实际撞到袋后沿包皮 |
| `return.pcm` | 穿过网兜后首次落到斜滑道 |

## 格式与重建

每个文件都是无头的 48 kHz 单声道有符号 16 位小端 PCM。先按轻、中、重三层排列，每层四个变体。每段 5,280 帧，时长 110 ms，每个文件 126,720 字节。替换时要保留排列、帧数和首尾零点。游戏在编译时嵌入这些文件。

在项目根目录运行以下命令，可在独立目录重建资源并检查项目内的波形。

```powershell
python tools/audio_qa/synthesize.py --output target/audio-qa/rebuilt
python tools/audio_qa/measure.py --output target/audio-qa/bank.csv
```

生成脚本需要 Python 3.10+ 和 NumPy。本次用 NumPy 2.2.6 验证了字节一致性。省略 `--output` 时，生成脚本会直接写入本目录。

[采样库](../../crates/billiards-desktop/src/strike_audio/bank.rs)按出杆速度或实际法向冲量在相邻力度层之间插值，校正叠加能量后再施加力度曲线，并按相机位置计算声像和距离衰减。每杆轮换变体，同一杆内的接触根据球号和首次接触时刻选取变体，回放沿用该杆的选择。[混音器](../../crates/billiards-desktop/src/strike_audio/mixer.rs)统一处理短混响和峰值限制。

斯诺克杆手动压杆时，采样库会略微减弱皮头的高频短响，在同一个声部中叠加白蜡木回响。启动时预先计算两组阻尼振动，出杆时按杆身硬弹、实际下弯量和释放程度混合。回放沿用触球时的参数和采样变体。压杆关闭、定速试杆和其他球杆都沿用原采样。
