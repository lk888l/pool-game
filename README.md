# 中式台球仿真框架

这个 Rust 工作区提供可独立运行的台球仿真、练习会话和 Windows 3D 桌面游戏。训练模式包含两球正碰、薄切、碰库，以及 16 球的三角开球和散球走位。游戏与无窗口回归测试共用球桌、击球命令、Rapier 求解器和规则接口。

[斯诺克杆瞄准时的剑纹](docs/visual-review/snooker-ash.webp) · [前节与铜先角近景](docs/visual-review/snooker-ferrule.webp) · [TV 配色散球](docs/visual-review/tv-spread.webp) · [整架开球动图](docs/visual-review/tv-break.webp)

## 启动与操作

使用 Rust 1.97.1 或更高版本及 Windows MSVC 工具链。在仓库根目录执行以下命令。首次构建会编译 Bevy 渲染器。

```sh
cargo run --release
```

也可以向程序传入内容清单的路径，例如 `cargo run --release -- assets/catalog.ron`。省略参数时，程序依次在当前目录、可执行文件所在目录和源码开发目录查找 `assets/catalog.ron`。将构建好的 EXE 和整份 `assets` 目录放在一起即可分发。

| 操作 | 输入 |
| --- | --- |
| 瞄准，调整视角高度 | 左右、前后移动鼠标 |
| 缩放击球视角 | 杆后视角下单击左键缩小至 0.5 倍，或按 `Ctrl` + 左键放大至 2 倍。出杆、复位、切换练习或从俯视返回后均保留所选倍率。再次单击左键还原 |
| 精细瞄准 | 按住任意一侧 `Shift` 或鼠标右键，锁定俯仰，只调整水平方向 |
| 切换中式小头、斯诺克小头、美式大头 | `C`，或在设置中点选 |
| 打感设置 | 球停稳时按 `F2`，拖动滑块，方向键选行及微调，`Tab` 切页，`Home` 恢复默认，`F2` 或回车保存，`Esc` 取消 |
| 按当前瞄准方向试杆 | `T` 出球 2.0 m/s，`Shift + T` 出球 4.5 m/s，受当前台呢的最高速度限制 |
| 拉近、拉远杆后视角 | 滚轮 |
| 中心击球 | 按住 `S`，鼠标向后拉，再向前推到触球。前推速度决定出球速度。松开 `S` 可取消未完成的运杆 |
| 切换杆后与正俯视，查看台面内沿和球径 | `O` |
| 载入正碰、薄切、碰库、开球、散球 | `1`、`2`、`3`、`4`、`5` |
| 切换清单中的上一个、下一个练习 | `[`、`]` |
| 复位当前球形 | `R`，球在运动中也能复位 |
| 查看操作、释放或重新捕获鼠标 | 按住 `H` 查看帮助，`Esc` 释放，单击窗口重新捕获 |

所有球停稳后可继续从当前位置击球。入袋后其余球仍会完成运动，按 `R` 可重新练习。

## 先试三杆

按 `3` 进入碰库，先按 `T`，再按 `R` 复位后按 `Shift + T`。按 `O` 可以看全台球路，俯视下也能按 `T` 试杆。按 `2` 再试一次 `T`，看切球时目标球的方向。按 `4` 再用 `Shift + T` 开球，或按 `5` 看全套球的配色与反光。

停稳后，右上角和 `F2` 面板下方会显示上一杆的母球路程，以及母球第一次碰库前后的球速。路程按每个物理步的球心位移累加，不含入袋后的下落。碰库读数包含沿库速度，斜入库时不能直接用出入速比推算回弹系数。想对比两组参数，保存后用 `R` 复位，保持瞄准方向和试杆力度一致。

第 3 组按 `T` 出杆，方向为初始的 (0.8, 0.6)，出球速度为 2.0 m/s。两次只改动「库边回弹」，实际运行结果如下。

| 库边回弹 | 第一次入库 | 第一次离库 | 碰库次数 | 母球路程 |
| ---: | ---: | ---: | ---: | ---: |
| 0.810（默认） | 1.382 m/s | 1.020 m/s | 3 | 3.868 m |
| 0.790 | 1.382 m/s | 1.012 m/s | 3 | 3.782 m |

- **碰库太远**时先把「库边回弹」从 0.810 降到 0.790。轻杆合适、重杆太远时，只把「重碰库降幅」从 0.220 提到 0.240。两项的差是重碰库时的最低回弹比。
- **擦库角度**主要受「库布摩擦」影响。默认值为 0.300。斜入库时，摩擦会同时改变沿库速度、滚动和侧旋。设为 0 会关闭碰库瞬间的旋转传递。只想缩短纯滚动距离时，调高「滚动阻力」即可。
- **侧旋衰减**可在 0.1–30.0 rad/s² 之间调整，方向键每次微调 0.1 rad/s²。数值越小，侧旋保持越久。球停止移动后仍可能原地旋转，需要等它停转才能打下一杆。
- **碰库前后旋衰减**在 `F2` 的「台面与球速」页调整。默认倍率为 1.00，可在 0.10–2.00 之间以 0.05 为步长微调。想让前旋、后旋保持更久，可以先试 0.50。倍率同时影响碰库时的前后旋损失和离库后的滑动摩擦。调低时滑动会持续更久，球的走位也会改变。球恢复纯滚动或碰到其他球后，台呢摩擦恢复正常。即使库布摩擦为 0，离库后的滑动阶段仍受倍率影响。
- **切球偏移**用「球间摩擦倍率」调。0 关闭球间摩擦，1 使用原始拟合。球球回弹控制正碰时向目标球传递的速度。
- **瞄准**默认横向 0.85、纵向 0.70 毫弧度/鼠标计数，精瞄倍率 0.16。按住精瞄时，每个计数在一米处对应约 0.14 mm 横移。平滑时间默认 12 ms，可设为 0。按下 `S` 即锁定屏幕上的方向，前推时用约 18 ms 的速度平滑减小单帧波动，单独用「运杆倍率」调出杆速度。

保存后可直接继续下一杆，既有球位和上一杆记录保留。默认清单的个人设置保存在 `assets/catalog.player.ron`，其他清单使用同目录的 `<清单名>.player.ron`。换杆快捷键会记住选择。球台设置按台呢 ID 共用，修改后保存该台呢的整份参数。要重新使用 [台呢文件](assets/cloths/chinese-cloth.ron) 的默认值，按 `F2`、`Home`，再保存。这也会重置鼠标和球杆。目录不可写或已有设置文件无效时，界面会提示仅在本次运行生效。

## 训练室与球桌美术

桌面程序用 `assets/table-visuals.ron` 按球桌 ID 选取桌体 GLB。模型原点在桌心正下方的地面，单位为米，X 沿长边、Y 向上。清单中的 `reference_m` 顺序为台面内长、台呢离地高度、内宽。新球桌 ID 可先用默认支架试打，待桌体完成后再登记模型。单独传入的练习清单也可以使用随程序分发的美术资源。

球桌以乔氏 Q8 金腿的整桌照片、部件特写和外径为依据。木沿冠部的外部包络为 2.820 × 1.540 × 0.850 m。厂方内沿为 2.540 × 1.260 m，训练台沿用 2.540 × 1.270 m 的内沿和原有球路。桌体包含枫木漆面围板、香槟金插条、六面切角的金腿和弯制铜滑道。库鼻、皮口、袋内衬和棉线网兜按照 `TableSpec::geometry()` 的袋位生成。[乔氏 Q8 金腿配置与细节](https://www.joy147.com/newsinfo/106285.html)

以直径 57.15 mm 的球作尺，默认台面的净长约为 44.4 个球径，净宽约为 22.2 个。默认杆后视点在母球后方约 0.84 m、台呢上方约 0.20 m，仰角 11.7°，垂直视场角 31.5°。滚轮只改变视距。按 `O` 可切换到正俯视。正交投影保持两端库边等宽，木沿外框按窗口宽高比自动取景，为上方的信息卡和下方的提示留出空间。[上一版的 1080p 取景对照（左为调整前，右为调整后）](docs/visual-review/table-framing.webp)。

库边宽度按俯视投影、从直库鼻线向外计算。当前模型的包布段为 60 mm，其外长边有 75 mm 木沿、端边有 80 mm 木沿。这是参照实机 ShootersPool 的乔氏桌和厂方照片做的美术取值，不是厂方公布的截面数据。包布从库鼻向木沿缓升，接缝在袋口处绕过木沿的圆角，碰撞鼻线与袋口捕获线不随美术截面移动。

乔氏配置表列出的台呢为利百文 8848。台面采用 2048² 的颜色、法线和粗糙度贴图，每块纹理覆盖 96 mm，附完整 mip 链和 8 倍各向异性过滤。短绒的纤维方向沿台面长轴，各条库布沿自身长轴包覆库鼻。着色器对矩形灯面采样，按入射方向、观察方向和倒伏绒毛的角度计算掠射光泽。材质参数按厂方照片调校。[利百文中式 8848](https://www.liberwintex.com/Chinese/76.html) · [Filament 布料反射模型](https://google.github.io/filament/main/filament.html#materialsystem/clothmodel)

桌面程序默认最大化，以原生窗口像素前向渲染，使用 2× MSAA。球组参考 [Aramith Tournament Pro-Cup TV](https://aramith.com/regular-range-pool/) 和 [TV 配色说明](https://www.pooldawg.com/pool-table-accessories/pool-and-billiard-balls/billiards-snooker-and-pool-ball-sets/aramith-tournament-pro-cup-tv-set)。母球六红点，4/12 粉色，7/15 棕色，9–15 为条纹球。自制数字图集、双色嵌圈和条纹随物理姿态旋转。球面使用同一层抛光树脂，法线采用线性 RGBA16F，粗糙度包含稀疏微磨痕。顶灯由两条长灯和五条横灯组成，球面单独求解七条灯的反射。台呢、房间和最近四颗球也会参与反射与遮蔽。邻球使用简化的球形和平均色，未逐个反射邻球号码。

球杆按 [10.5 mm 中式碳纤维杆](https://www.woodscues.com/products/3-4-joint-carbon-fiber-shaft-chinese-8-ball-cue)、[白蜡木斯诺克杆](https://peradon.com/media/136600/40256-peradon%202019%20lo-res.pdf) 的结构制作。斯诺克杆采用 9.5 mm 皮头、黄铜先角、白蜡木前节和乌木插花。前节以略带倾角的年轮与锥面相交生成[朝向皮头的剑纹](https://www.snookercoaching.co.uk/tech3_.pdf)。保留的美式杆使用 12.5 mm 皮头。当前三种杆统一按平杆中心击球，换杆改变外观及瞄准时杆头遮挡，不给同一杆速额外增加力量或旋转。

可在 Blender 中打开 `art/q8-cabinet.blend` 和旧版双灯 `art/training-luminaire.blend`。在仓库根目录依次执行下列命令，第一步用 NumPy 和 Pillow 生成桌体 GLB，第二步用 Blender 4.5 LTS 同步可编辑模型、烘焙桌下遮蔽并导出旧版灯具。当前七条灯的灯架和发光面由 `studio.rs` 生成。使用安装了 NumPy、SciPy 和 zstandard 的 Python 运行最后一条命令，可单独重烘台呢、木沿和皮口。

```sh
python art/build_q8_glb.py
blender --background --factory-startup --python art/build_models.py
python art/materials/bake.py cloth timber leather
```

重烘六红点底色、旧版 1 号球和共享抛光贴图时运行 `python art/materials/bake.py balls`，重烘球体专用环境探针时运行 `python art/bake_ball_probe.py`。球体的 ORM 绿色通道存储绝对感知粗糙度，对应的材质倍率应保持为 1.0。旧版粗糙度倍率贴图与当前配置不兼容。

训练室的共享反射贴图位于 `assets/studio`，可用 `python art/bake_studio_probe.py` 重烘，供桌体、金属等表面使用。球体改用同目录的 `ball-room-specular.ktx2` 和 `ball-room-diffuse.ktx2`，两者来自同一原创房间辐亮度场；镜面查询按房间包围盒校正视差。球体探针不烘入顶灯和绿色台呢光带，避免与动态灯具反射及台呢回光重复叠加。清单中的 `feet_xz_m` 对应调平脚在模型空间的接地点。桌面层还在入袋事实发生后播放约 0.21 秒的落袋动作，击球报告使用实际越过捕获线的物理步。

## 模块与固定步

| 包 | 使用方与边界 |
| --- | --- |
| `billiards-domain` | 普通 Rust 数据和内容加载器。它校验配置，并从台面规格生成可见库边、碰撞轮廓和袋口判定线 |
| `billiards-sim` | 依赖领域包和无窗口 Bevy/Rapier。接收 `SimControl` 命令，每个固定步公布 `SimState` 中的球姿态、速度及本步事实 |
| `billiards-game` | 通过 `GamePlugin` 安装仿真，管理 `Session`，汇总 `ShotReport` 并调用规则。工具和桌面玩家均从 `Session::shoot` 出杆 |
| `billiards-desktop` | 用 Bevy 渲染桌面场景，处理鼠标、相机和 HUD。真实击球由会话提交，桌面按照仿真输出更新画面 |

世界使用米、千克和秒。原点在台面中心，X 沿长边，Z 沿短边，Y 向上。球形中的位置描述球心在台面上的投影。`height_m` 表示台呢上表面离地高度，仿真使用台面局部坐标。默认桌内沿为 2.540 × 1.270 m，球半径为 0.028575 m，质量为 0.165 kg。角袋和中袋的 0.084 m、0.087 m 是两袋角之间的净宽。[中国台球协会比赛球台标准，第 4.3 节](https://www.cbsa.org.cn/MobileAdaptations/NewListDetails.aspx?id=66ECC887213BA515&key=8088BC038344C4523B5F8ECBC7425072)

每秒 240 个固定步。每步内部使用 8 个 Rapier 子步和 0.20 mm 的接触预测距离，在最高 5 m/s 出球速度下解析薄切接触。游戏指令和击球报告按外层固定步计时。画面在相邻两个固定步之间插值，球号、贴地阴影和邻球反射跟随同一姿态。击球后按杆速播放短暂的送杆与收杆动作，送杆幅度受前方球位限制。每步按下列顺序运行。

1. 会话在 `SimSet::Input` 提交复位或已获许可的一杆。复位会丢弃前一杆积存的指令和事实。
2. 仿真施加中心击球并更新球底滑动、滚动阻力。Rapier 完成刚体同步、球球和球库接触求解以及位置回写。球心约束在水平面内，球体保留三轴自转。
3. 仿真检查球心从台内向袋内越过的有限线段，记录接触、入袋和停稳事实，发布球的快照。
4. 会话在 `SimSet::Output` 收集事实，全部在台球停稳后裁决一次。每杆从第一个物理步开始编号。同一步的事实按类型和业务 ID 稳定排序，同一 tick 表示同一离散时间步。

### 碰撞和速度

默认参数根据中式训练台的手感调校，未对真实乔氏胶条或 ShootersPool 内部参数做测量。[中台协比赛球台标准](https://www.cbsa.org.cn/MobileAdaptations/NewListDetails.aspx?id=66ECC887213BA515&key=8088BC038344C4523B5F8ECBC7425072) 用从发球线大力击向底库后的四库半（±200 mm）检验整桌，没有给定具体出杆速度或单次碰库系数。[Mathavan 等的斯诺克直库实验](https://drdavepoolinfo.com/physics_articles/Mathavan_IMechE_2010.pdf) 报告的纯滚垂直入库平均出入速比约为 0.818，同时说明了接触高度与旋转的重要性。游戏保留平面近似，库鼻与袋角沿用现有可见轮廓。

| 设置 | 轻碰 | 重碰 | 切向响应 |
| --- | ---: | ---: | --- |
| 球库法向恢复系数 | 0.810 | 0.590 | 库布摩擦 0.300 |
| 球球法向恢复系数 | 0.960 | 0.925 | Alciatore 拟合 × 0.92 |

- 使用接触点法线上的相对接近速度，低于 0.8 m/s 取轻碰值，高于 4.5 m/s 取重碰值。区间内将速度归一化为 `t`，降幅乘以 `t²(3−2t)`。大力擦库时，沿库分量不会触发额外法向损耗。
- 新球球接触在一个物理子步内回推相切时刻，校正冲量方向和力臂。球间摩擦取两球接触点的相对切向速度，含双方自转，参考 [Alciatore 拟合与碰撞研究](https://link.springer.com/article/10.1007/s11071-021-07117-4)。Rapier 先解摩擦再解回弹，球库和球球都用完整冲量限制滑动摩擦，不额外旋转出球方向。将 `ball_friction` 改为 `Frictionless` 或省略可关闭球间摩擦。
- 滑动摩擦 0.20，滚动阻力 0.009，侧旋以 7.5 rad/s² 衰减。旧清单省略速度区间、球球降幅、摩擦倍率或侧旋衰减时，分别取 (2, 5) m/s、0、1、10.9 rad/s²。旧清单省略库边降幅和库布摩擦时两者均为零。
- 正碰等质量静止球时，目标球获得入射法向速度的 `(1 + e) / 2`，轻杆约 98%，重杆约 96.25%。入库时则按 `e` 反弹。离库时球底通常还在滑动，台呢摩擦继续改变球速和滚动方向，直至恢复纯滚动。
- 库鼻的有效接触点高于球心 0.15 个半径，约为球径的 0.575 倍高。这个数值根据两库球的红点运动调校。碰撞检测仍沿用可见的库边和袋肩轮廓。求解器让法线通过球心，沿库摩擦则同时改变侧旋和沿库滚动。「碰库前后旋衰减」只缩放垂直撞向库边的滚动损失，以及随后重新滚动前的滑动摩擦。

运行 `cargo test -p billiards-sim --test dynamics -- --nocapture` 可查看正碰库、擦库、正逆侧旋对照和薄切误差。下表用母球在距长库接触线 0.60 m 处垂直出杆，速度单位均为 m/s。入库读数取碰撞前一固定步，离库读数取发生碰撞的固定步末。

| 出杆 | 入库 | 刚离库 | 再过 0.20 s |
| ---: | ---: | ---: | ---: |
| 1.00 | 0.653 | 0.529 | 0.365 |
| 2.00 | 1.422 | 1.128 | 0.799 |
| 4.50 | 4.230 | 2.506 | 2.114 |

### 斜碰与侧旋对照

两段 60 帧录像中的球心轨迹和红点位置用于估算碰库前后的旋转。下表取每次碰库后约 0.10 秒的角速度大小，单位为 rad/s。受透视和重复帧影响，录像读数只用于校准量级和方向。

| 球路 | 录像估算 | 默认参数仿真 |
| --- | ---: | ---: |
| 以 0.80 m/s 近正碰，反向滚动 | 约 16 | 16.1 |
| 向短库 0.67 m/s、沿库 0.76 m/s，第一库后侧旋 | 约 19 | 19.6 |
| 约 0.36 秒后碰长库，第二库后同向侧旋 | 约 15 | 14.9 |

另用固定库边回弹 0.80、库布摩擦 0.14 检查顺逆塞。来球以 1 m/s 纯滚动，沿库 0.6 m/s、向库 0.8 m/s。各格为刚离库时的速度（m/s）和相对法线的角度。[Mathavan 对照模型](https://github.com/ekiefl/pooltool/blob/b0d23067c9eb6002397da577217f83af9a1b9bc3/pooltool/physics/resolve/ball_cushion/mathavan_2010/model.py) 采用 0.635 球径库鼻。

| 入库侧旋 | 游戏求解 | Mathavan 对照 |
| --- | --- | --- |
| 无 | 0.808 / 37.59° | 0.781 / 35.54° |
| 顺塞 +40 rad/s | 0.930 / 46.51° | 0.934 / 46.99° |
| 逆塞 −40 rad/s | 0.769 / 33.72° | 0.753 / 32.43° |

顺逆塞测试直接设置入库侧旋。桌面运杆当前只提供中心击球，斜碰库和球球摩擦也会产生侧旋。

## 添加一个球形

在 `assets/practices/` 新建 `three-ball.ron`。以下配置沿用现有器材，在同一张台上放置三球。

```ron
(
    id: "three-ball",
    name: "Three-ball practice",
    table: "chinese-nine-foot",
    cloth: "chinese-cloth",
    aim: (x: 1.0, z: 0.0),
    balls: [
        (id: "cue", role: Cue, position: (x: -0.65, z: 0.0)),
        (id: "one", role: Object, position: (x: 0.15, z: 0.0)),
        (id: "two", role: Object, position: (x: 0.55, z: 0.22)),
    ],
)
```

将 `"practices/three-ball.ron"` 追加到 `assets/catalog.ron` 的 `practices` 列表。重新启动，用 `]` 切到新练习。路径相对于清单，`table` 和 `cloth` 通过 ID 引用已注册的器材。每个球形需要一颗母球和互不重复的球 ID。目标球 ID 使用 `"1"` 到 `"15"` 可指定对应号码，其他 ID 按目标球在列表中的顺序循环分配。切换台呢时，复制台呢配置、指定新的 ID 和参数、在 `cloths` 中注册，再更新球形的 `cloth` 引用。

## 接入一种规则

实现 `RuleSet`，在装配应用时传入实例。下面的训练规则要求这一杆至少碰一次库，否则等待玩家复位。若球已入袋也等待复位。

```rust
use billiards_domain::{FactKind, Setup};
use billiards_game::{GamePlugin, RuleSet, Ruling, ShotReport};

#[derive(Clone)]
struct BankPractice;

impl RuleSet for BankPractice {
    fn adjudicate(&mut self, _: &Setup, shot: &ShotReport) -> Ruling {
        let banked = shot.facts.iter().any(|f| matches!(f.kind, FactKind::RailContact { .. }));
        let pocketed = shot.facts.iter().any(|f| matches!(f.kind, FactKind::Pocketed { .. }));
        if banked && !pocketed { Ruling::Continue } else { Ruling::AwaitReset }
    }
}

// 在已有 Bevy App 和 Catalog 的宿主中
// app.add_plugins(GamePlugin::new(catalog).with_rules(BankPractice));
```

有跨杆状态的规则可以实现 `reset(&mut self, setup: &Setup)`，在载入或复位练习时清空状态。物理事实保留球、库边或袋口的业务 ID。无窗口宿主安装 `MinimalPlugins` 和同一 `GamePlugin`，按 `TimeUpdateStrategy::ManualDuration` 推进时间。可运行的接入示例在 `crates/billiards-game/tests/session.rs`。

## 回归验证

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test -p billiards-sim -p billiards-game --locked
```

最后一条只选取仿真与会话包，适合没有图形设备的环境。回归覆盖滑滚转换、停稳、碰撞速度、袋角与袋口、复位、不同渲染节奏和第三方规则接入。桌面验收依次试打五个球形，使用俯视检查出球方向、碰库与袋口对齐，再复位重复同一杆。

在 Windows 上运行 `python tools/visual_qa/run.py . after` 可复现画质验收，需要 Python 3.10+ 和 Pillow。工具在 `target/visual-qa` 中装配单独的 Release 验收程序，使用游戏本身的输入、相机、渲染和仿真系统。它依次抓取杆后、俯视、中袋、角袋、低侧、顺逆绒向，号码球、母球、三支球杆、设置、开球和散球机位，记录慢移镜头与滚动，并核对五种出杆的碰撞和入袋事实。比较两个版本时，可将第一个参数指向保存的旧工作区，用不同标签分别保存输出。

运行 `python tools/visual_qa/run.py . feel --modes calibrate break views motion shots bench` 可再验证两条操作流程。`calibrate` 在碰库练习按 `T`，停稳后用 `F2` 把库边回弹从 0.810 调到 0.790，保存并按 `R` 复位重打。`break` 通过 `Shift + T` 开球并检查整架接触和停稳。两项都使用隔离的设置文件，保留玩家的个人参数。

性能采样使用 1920 × 1080 的隐藏渲染窗口，关闭垂直同步，预热 8 秒，再连续采样 30 秒。脚本在瞄准、运杆和滚动过程中记录相邻帧的实际时间间隔，采样阶段单独运行。用 `perf.json` 查看 P95、P99 和平均帧率，`frame-ms.csv` 保留原始样本。

[早期树脂球对照（旧版灯具）](docs/visual-review/resin-phenolic.webp) · [材质实现、素材来源和验证记录](docs/visual-review/resin-phenolic.md)。两列均为本工程的渲染画面，使用相同的球形、机位、灯光和曝光。[前一轮母球与 1 号球对照](docs/visual-review/resin-finish.webp)。[上一轮的库边与球体对照](docs/visual-review/q8-rail-resin.webp)

上一轮 Q8 调整在 RTX 3050 Laptop GPU、Vulkan 驱动 595.97 上测得的平均帧率分别为 48.6 和 27.3 FPS，P95 帧时间分别为 22.32 和 42.04 ms。两次运行的整卡利用率中位数均为 99%。[整桌与袋口同机位对照](docs/visual-review/q8-8848.webp) · [台呢顺逆绒向对照](docs/visual-review/q8-8848-nap.webp) · [1080p 采样记录](docs/visual-review/q8-8848-1080p.json)

更早的训练室优化记录保存在这里。[当时的性能数据](docs/visual-review/windows-1080p.json) · [五组同机位对照](docs/visual-review/comparison.webp) · [中袋慢进连续画面](docs/visual-review/slow-pocket.webp)
