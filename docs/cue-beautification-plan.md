# 全系列球杆样式美化实施计划（供接力执行）

## 1. 任务目标与严格约束

### 用户需求
> 当前所有球杆的样式需要美化，斯诺克小头杆的木纹和剑纹路做的还可以，但是也可以美化，斯诺克小头杆要一体的，不要现在分体的，并且后把样式也要美化。但是不要大幅度修改画质、光影、材质。

### 严格约束（不可违反）
1. **禁止大幅修改画质、光影、着色器与基础 PBR 材质**：
   - 不修改 `assets/shaders/*`、`crates/billiards-desktop/src/table_light.rs`、`crates/billiards-desktop/src/studio.rs`、`crates/billiards-desktop/src/gt7.rs`、`crates/billiards-desktop/src/surface.rs`。
   - 所有球杆美化均通过**程序化 RGBA8 sRGB 反照率贴图**（沿用 `cue.rs` 中 `wood_grain` 的 Mipmap + 16x 各向异性过滤方案）+ 现有的 `Palette` / `StandardMaterial` 基础质感（如 `ebony` 清漆、`ash`/`maple` 缎面木质、`graphite` 碳纤、`wrap` 哑光握把、`brass`/`chrome`/`copper`/`ivory` 金属与先角）+ 合理的 `sections(kind)` 车削分段来完成。
2. **着色器段数硬上限 `MAX_SECTIONS = 24`**：
   - `crates/billiards-desktop/src/table_light.rs` 中 `const MAX_SECTIONS: usize = 24;` 且 `assert!(pieces.len() <= MAX_SECTIONS);`，对应 `assets/shaders/table_light.wesl` 中的 `pieces: array<CueSection, 24>`。
   - 巧克球冠占 6 段 + 皮头 `Finish::Leather` 占 1 段 = 固定 7 段，因此**每根球杆在皮头之后最多只能有 17 段**。
3. **最大半径硬上限 `<= 0.016 m`**：
   - `cue.rs::tests::all_tapers_fit_the_shader_shadow_and_reflection_bound` 强制要求每段 `s.radius.max(s.bottom) <= 0.016`。
4. **单调递增锥度 + 尾堵收窄硬不变量**：
   - `crates/billiards-desktop/src/cue/clearance/tests.rs::the_swept_volume_reaches_the_bumper_at_full_draw_plus_the_address_gap` 强制要求：
     - 除最后一段（尾堵）外，所有段必须满足 `p.bottom >= p.radius`；
     - 最后一段（尾堵）必须满足 `last.radius >= last.bottom`。
5. **保持杆体锥度与避障物理测试兼容**：
   - 各球杆前肢（尤其是 `Chinese`）的外径与锥度曲线不要偏离原有轮廓，确保 `cue/clearance/tests.rs` 中全部测试（如中式杆贴库 `aim.tip.height ≈ 0.28`、贴障碍球极限抬杆等）一次性通过。

---

## 2. 当前工作区现场状态（重要交接信息）

当前 `git status` 有 4 个未提交的修改文件，来自前序中断会话：

| 文件 | 修改时间 | 内容说明 | 处理建议 |
| --- | --- | --- | --- |
| `crates/billiards-desktop/src/controls.rs` | 15:23 | 默认镜头距离 `1.10 -> 1.25`，范围 `0.70..2.60 -> 0.80..2.70` | **保留不动**（三文件自洽，便于默认视角看到更多球杆后把） |
| `crates/billiards-desktop/src/scene.rs` | 15:23 | 默认 FOV `25° -> 20°`、更新 `below_center` 与 `view_tests` | **保留不动** |
| `tools/visual_qa/driver.rs` | 15:23 | `free_play` 中同步更新 FOV 断言为 `20°` | **保留不动** |
| `crates/billiards-desktop/src/cue/snooker.rs` | 15:56 | **上个任务中断在此**：已将 `WIDTH` 拆分为 `ASH_WIDTH = 256`、`BUTT_WIDTH = 512`；将 `noise` 改为 `pub(super)`；微调了白蜡木剑纹与四面插角木皮；重写了 `butt_color` 为一体杆黑檀 + 四面主玫瑰木插角 + 四面对角安博纳树瘤次插角 + 顶部名牌铭板 + 尾部金/枫木细环 | **基于此继续完成并做视觉复核** |

### 当前编译阻塞点
- `crates/billiards-desktop/src/cue.rs` 尚未同步更新：
  - 仍在引用已删除的 `snooker::WIDTH`；
  - `sections(CueKind::Snooker)` 仍保留着旧的分体 3/4 铜接头（`1.082..1.096`）。

---

## 3. 关键架构与 UV 映射规则

在 `crates/billiards-desktop/src/cue.rs` 中：
- 每段由 `ConicalFrustum { radius_top: radius, radius_bottom: bottom, height: end - position }` 生成，`SIDES = 48`。
- **周向朝向**：`u = 0.0`（局部 `+X`）在击球瞄准视角下**正朝上对着玩家眼睛**；因此名牌、主剑纹脊线、主插角对称轴均应以 `u = 0`（`angle = 0`）为基准。
- **周向无缝**：所有纹理采样函数均使用 `angle = TAU * (u - u.round())` 与 `(angle.sin(), angle.cos())`，确保 `color(0.0, z) == color(1.0, z)`。
- **轴向 UV 连续映射**（Bevy `ConicalFrustum` 侧面为前 `2 * (SIDES + 1)` 个顶点，`v = 1.0` 在靠近皮头的 `position` 端，`v = 0.0` 在靠近尾部的 `end` 端）：
  - 若某程序化贴图覆盖轴向区间 `[span_start, span_end]`（单位：米），则对该材质的所有段统一重映射：
    ```rust
    let depth = end - *v * (end - position);
    *v = (span_end - depth) / (span_end - span_start);
    ```
  - 对应纹理生成器 `wood_grain(width, height, length_mm, color)` 中，`y = 0..h` 映射为：
    ```rust
    let z = (1. - (y as f32 + 0.5) / h as f32) * length_mm;
    ```
    从而 `v = 1.0`（`depth = span_start`）对应 `z = 0 mm`，`v = 0.0`（`depth = span_end`）对应 `z = length_mm`。
- **球面反射/阴影均值色**：`CueSections::pieces` 会传入 `resin_ball.wesl` 用于球面反射。凡是使用 `base_color: Color::WHITE` + `base_color_texture` 的程序化材质，必须在 `spawn()` 的 `tint` 分支中显式指定合理的平均 sRGB 代表色，禁止让 `Color::WHITE` 直接进入球面反射。

---

## 4. 五款球杆详细美化设计方案

### 4.1 斯诺克小头杆 `CueKind::Snooker`（9.5 mm，一体通杆）
- **结构改造（分体 → 一体）**：
  - 删除旧版 `1.082..1.096` 的分体中轮铜环。
  - `sections(CueKind::Snooker)` 改为：
    - `0.0049..0.013`：`Brass` 铜箍（`bottom = tip + 0.00008`）
    - `0.013..0.930`（`snooker::BUTT_START`）：`Ash` 白蜡木通杆前肢（`bottom = 0.01121`）
    - `0.930..1.444`：一体连续 `inlaid_ebony`（`bottom = 0.01460`）
    - `1.444..1.4475`：尾部极细加长把口装饰铜环 `Brass`（`bottom = 0.01462`，与 `snooker.rs` 中 `z = 512..519.5 mm` 的枫木/金丝边环精确对齐）
    - `1.4475..1.459`（`snooker::BUTT_END`）：`inlaid_ebony` 尾帽（`bottom = 0.01470`）
    - `1.459..1.473`：`Wrap` 尾堵（`bottom = 0.0140`）
  - 总段数：7 + 6 = 13 段（<= 24）。
- **贴图复核与打磨（`crates/billiards-desktop/src/cue/snooker.rs`）**：
  - 保留并验证当前 `ash_color` 的白蜡木剑纹、油润渐变与 4 拼英式多层木皮插角，确保 `ash_color(u, ASH_LENGTH_MM) == butt_color(u, 0.)`。
  - **重点排查项**：计算 `butt_color` 中次级对角树瘤插角 `cut2 = (z - 166.) * 0.019 - inset_diag` 与 `back2 = (z - 294.) * 0.038 - inset_diag` 在主面 `angle = 0°`（`inset_diag ≈ 3.9 mm`）的落点：在 `z = 371..400 mm` 处，`cut2` 可能在顶部主面短暂露出一小段杂色细条。渲染出图后务必重点检查该区域；若显得突兀，应收敛 `cut2`/`back2` 的斜率或起始位置，使主插角（玫瑰木）与次插角（金黄树瘤）在后把中上段干净收尖并优雅过渡到纯黑檀尾场与铭板。

### 4.2 中式小头杆 `CueKind::Chinese`（10.5 mm，高端黑科技碳纤中式杆）
- **风格定位**：现代旗舰中式黑八碳纤维小头杆——哑光碳纤前肢 + 钢琴黑檀清漆后把 + 香槟金/珍珠白/孔雀绿鲍鱼贝几何高阶镶嵌 + 压纹黑色荔枝/蜥蜴皮握把。
- **分段规划（`sections(CueKind::Chinese)`）**：
  - `0.0049..0.0062`：`Ivory` 超短白色瞄准垫片（`tip`）
  - `0.0062..0.014`：`Ebony` 先角垫座（`0.00535`）
  - `0.014..0.300` / `0.300..0.840`：`Graphite` 碳纤维前肢（`0.00655 -> 0.0109`，完全保持原有锥度以通过贴库避障测试）
  - `0.840..0.8435`：`Chrome` 接牙细环（`0.01095`）
  - `0.8435..0.8465`：`Brass` 香槟金接牙环（`0.0110`）
  - `0.8465..0.850`：`Chrome` 接牙细环（`0.01104`）
  - `0.850..1.058`：`ChineseButt`（清漆黑檀程序化镶嵌，前把，`0.0126`）
  - `1.058..1.063`：`Chrome` 握把上饰环（`0.01265`）
  - `1.063..1.356`：`ChineseWrap`（程序化压纹黑皮握把，哑光，复用 `palette.wrap` 基础粗糙度，`0.0145`）
  - `1.356..1.361`：`Chrome` 握把下饰环（`0.01453`）
  - `1.361..1.431`：`ChineseButt`（清漆黑檀程序化镶嵌，后袖，`0.01488`）
  - `1.431..1.435`：`Brass` 尾饰细环（`0.0149`）
  - `1.435..1.439`：`ChineseButt` 尾帽（`0.0149`）
  - `1.439..1.448`：`Wrap` 尾堵（`0.0143`）
  - 总段数：7 + 14 = 21 段（<= 24）。
- **程序化贴图**：
  - `chinese_butt`（`512 x 1024`，跨度 `0.850..1.439 m`）：
    - 基底：带细微丝绒木纹的钢琴黑檀。
    - 环饰：在接牙端（`z ≈ 2..12 mm`）、握把上下端及尾袖端绘制香槟金/珍珠白虚线“铁轨环（railroad index rings）”。
    - 前把（`z ≈ 18..198 mm`）：周向 6 组高低交错锋利矛尖插角（3 长主矛 + 3 短悬浮副矛），外框香槟金细线、内填珍珠白与深邃孔雀蓝绿鲍鱼贝微光渐变，矛底点缀悬浮菱形。
    - 后袖（`z ≈ 515..578 mm`）：与前把呼应的 6 组珍珠白/鲍鱼贝长菱形窗格与香槟金细框。
  - `chinese_wrap`（`256 x 512`，跨度 `1.063..1.356 m`）：
    - 深炭黑细粒荔枝/蜥蜴皮压纹（多尺度圆润颗粒噪声 + 极细微皮革缝线纹理，对比度克制、不脏不花）。

### 4.3 美式大头杆 `CueKind::American`（12.5 mm，经典手工插角美式杆）
- **风格定位**：经典美式手工定制球杆（Szamboti / Bushka / Mezz 风格）——北美硬枫木前肢 + 精钢接牙 + 金色雀眼枫木四面经典四色木皮黑檀尖插角 + 经典黑白花点爱尔兰亚麻缠线握把 + 黑檀镶嵌窗格后袖 + 象牙白 Hoppe 尾帽。
- **分段规划（`sections(CueKind::American)`）**：
  - `0.0049..0.023`：`Ivory` 经典美式象牙白先角（`tip`）
  - `0.023..0.290` / `0.290..0.745`：`AmericanMaple` 精选硬枫木前肢（`0.0067 -> 0.0104`，保留原锥度；在 `0.734..0.745` 贴图末端自带黑色酚醛接牙圈 + 银/白虚线装饰环）
  - `0.745..0.766`：`Chrome` 经典拉丝不锈钢接牙（`0.0108`）
  - `0.766..1.020`：`AmericanButt`（清漆，雀眼枫木 + 四面黑檀四色插角前把，`0.0128`）
  - `1.020..1.320`：`IrishLinen`（哑光，黑白细点爱尔兰亚麻缠线握把，`0.0146`）
  - `1.320..1.414`：`AmericanButt`（清漆，黑檀镶嵌窗格与菱形后袖，`0.01522`）
  - `1.414..1.428`：`Ivory` 经典象牙白 Hoppe 尾帽（`0.0153`）
  - `1.428..1.445`：`Wrap` 尾堵（`0.0148`）
  - 总段数：7 + 9 = 16 段（<= 24）。
- **程序化贴图**：
  - `american_maple`（`256 x 1024`，继承 `palette.maple` 法线/ORM/清漆，跨度 `0.023..0.745 m`）：
    - 浅蜜金色直纹硬枫木 + 柔和虎皮横向闪光（chatoyancy）+ 向接牙端渐暖的手油包浆 + 尾部 `11 mm` 黑色接牙圈与银/象牙虚线环。
  - `american_butt`（`512 x 1024`，清漆木纹材质，跨度 `0.766..1.414 m`）：
    - 顶部接牙酚醛黑圈 + 银/象牙虚线环（`z = 0..14 mm`）。
    - 前把（`z = 14..254 mm`）：温润琥珀色**雀眼枫木**（柔和卷纹 + 稀疏微小雀眼），四面（0°/90°/180°/270°）向上收尖的锐利黑檀插角，外到内 4 层传统美式木皮（黑 → 钴蓝 → 枫木白 → 暖红木/橙红 → 黑檀芯），每根黑檀尖内嵌一枚象牙白内凹菱形（notched diamond）。
    - 后袖（`z = 554..648 mm`）：深黑檀底色，上下两端配呼应的银/象牙铁轨环，中间四面嵌入带象牙白细框的雀眼枫木矩形窗格，窗格之间穿插象牙白菱形与银点。
  - `irish_linen`（`256 x 1024`，哑光握把材质，跨度 `1.020..1.320 m`）：
    - 高密度水平缠绕亚麻细线（`~1.2-1.5` 圈/毫米级别的明暗细横纹）+ 柔和随机分布的米白/银灰亚麻花点（black with white speck）。

### 4.4 开球杆 `CueKind::Break`（13.0 mm，重型碳纤力量冲球杆）
- **风格定位**：现代锦标赛重型冲球杆（BK Rush / Breach 风格）——强化先角与双古铜环 + 粗硬碳纤前肢 + 锻造/斜纹碳纤本体配古铜与钛灰力量折线（Speed Chevrons）+ 战术六角/防滑橡胶运动握把。
- **分段规划（`sections(CueKind::Break)`）**：
  - `0.0049..0.016`：`Ivory` 强化瞄准先角（`tip`）
  - `0.016..0.019`：`Copper`（`tip`）
  - `0.019..0.023`：`Ebony`（`tip`）
  - `0.023..0.0245`：`Copper`（`tip`）
  - `0.0245..0.340` / `0.340..0.730`：`Graphite` 粗硬碳纤维前肢（`0.00715 -> 0.0108`，保留原锥度）
  - `0.730..0.734`：`Copper`（`0.01085`）
  - `0.734..0.751`：`Ebony` 接牙圈（`0.0110`）
  - `0.751..0.755`：`Copper`（`0.01105`）
  - `0.755..1.002`：`BreakBody`（缎面碳纤 + 古铜/钛灰力量折线前把，`0.0131`）
  - `1.002..1.008`：`Copper` 握把上铜环（`0.0132`）
  - `1.008..1.365`：`BreakGrip`（哑光橡胶战术防滑握把，`0.0149`）
  - `1.365..1.371`：`Copper` 握把下铜环（`0.0150`）
  - `1.371..1.451`：`BreakBody`（碳纤斜纹 + 古铜/钛灰几何环与徽标后袖，`0.0153`）
  - `1.451..1.466`：`Wrap` 重型尾堵（`0.0148`）
  - 总段数：7 + 15 = 22 段（<= 24）。
- **程序化贴图**：
  - `break_body`（`512 x 1024`，缎面碳黑基底，跨度 `0.755..1.451 m`）：
    - 细腻斜纹碳纤维编织底纹（炭灰微明暗交替，保持沉稳高级感）。
    - 前把（`z = 0..247 mm`）：4 面锐利向前的双层古铜金 + 枪灰钛色尖锋折线条纹与工业风细刻度线。
    - 后袖（`z = 616..696 mm`）：呼应的古铜/钛灰宽窄装饰环与极简力量折线徽章。
  - `break_grip`（`256 x 512`，哑光橡胶材质，跨度 `1.008..1.365 m`）：
    - 战术防滑橡胶纹理：细密六角/斜向滚花颗粒 + 4 条纵向浅凹导汗槽 + 槽边极细暗古铜点缀线。

### 4.5 跳杆 `CueKind::Jump`（13.0 mm，敏捷精准跳杆）
- **风格定位**：专业短柄精准跳杆（Mezz Air Drive / Jacoby 风格）——硬质白先角 + 精选浅枫木硬弹前肢 + 精钢/黄铜快拆接牙 + 深黑檀/暗红木配火焰枫木与金色飞镖尖插角 + 尾段微滚花飞镖握把区。
- **分段规划（`sections(CueKind::Jump)`）**：
  - `0.0049..0.014`：`Ivory` 硬质跳球先角（`tip`）
  - `0.014..0.018`：`Ebony` 碳黑垫圈（`tip`）
  - `0.018..0.021`：`Brass` 细铜饰环（`tip`）
  - `0.021..0.340` / `0.340..0.690`：`JumpMaple` 浅色硬枫木跳杆前肢（`0.0082 -> 0.0112`，保留原锥度；末端 `10 mm` 带黑色快拆衬圈与金环）
  - `0.690..0.700`：`Brass` 快拆接头铜环（`0.0114`）
  - `0.700..0.706`：`Chrome` 银色快拆衬环（`0.01148`）
  - `0.706..0.842`：`JumpButt`（清漆深黑檀/暗红木 + 火焰枫木与金色飞镖尖插角，`0.01265`）
  - `0.842..0.846`：`Brass` 握把上细环（`0.01268`）
  - `0.846..0.988`：`JumpGrip`（哑光微菱形滚花短柄跳球握把，`0.0137`）
  - `0.988..0.992`：`Brass` 握把下细环（`0.01373`）
  - `0.992..1.036`：`JumpButt`（匹配黑檀尾帽 + 金/枫木细环，`0.0140`）
  - `1.036..1.050`：`Wrap` 紧凑尾堵（`0.0136`）
  - 总段数：7 + 13 = 20 段（<= 24）。
- **程序化贴图**：
  - `jump_maple`（`256 x 1024`，复用 `styles.rs` 中的硬枫木木纹函数，适配跳杆长度 `669 mm`）。
  - `jump_butt`（`512 x 1024`，清漆，跨度 `0.706..1.036 m`）：
    - 深色稳定黑檀/暗紫檀底色，上把 4 面锐利火焰枫木 + 金铜细线飞镖尖插角，辅以简洁银/金虚线环；尾帽带双细金环。
  - `jump_grip`（`256 x 512`，哑光，跨度 `0.846..0.988 m`）：
    - 细密微菱形防滑滚花握把纹（适配飞镖式与钟摆式跳球手感）。

---

## 5. 代码组织与实施步骤

### 步骤 1：新增 `crates/billiards-desktop/src/cue/styles.rs`
- 复用 `super::snooker::noise`（可在此基础上封装 `fbm`、抗锯齿 SDF 边缘 `aa_mask`、虚线铁轨环 `railroad_ring`、尖插角几何 `point_mask` 等通用纯函数）。
- 实现 4 款球杆的各段轴向常量与颜色采样函数：
  - `chinese_butt_color(u, z)`、`chinese_wrap_color(u, z)`
  - `maple_shaft_color(u, z, length_mm, r_tip, r_joint)`（供 American 与 Jump 共享）
  - `american_butt_color(u, z)`、`irish_linen_color(u, z)`
  - `break_body_color(u, z)`、`break_grip_color(u, z)`
  - `jump_butt_color(u, z)`、`jump_grip_color(u, z)`
- 添加单元测试：
  - 所有贴图采样函数在 `u = 0.0` 与 `u = 1.0` 上周向无缝（色差 `<= 1`）；
  - 关键造型特征色验证（中式插角、美式雀眼与四色尖、爱尔兰亚麻花点、开球杆铜色折线、跳杆飞镖插角）。

### 步骤 2：重构并更新 `crates/billiards-desktop/src/cue.rs`
- 引入 `mod styles;`。
- 泛化 `wood_grain(width: usize, height: usize, length_mm: f32, color: impl Fn(f32, f32) -> [u8; 4]) -> Image`（不再硬编码 `snooker::WIDTH`）。
- 扩展 `Finish` 枚举以区分各球杆专属程序化表面，或为每种 `Finish` 提供清晰的材质句柄 + 轴向 UV 跨度 `Option<(f32, f32)>` + 球面反射均值色 `Color`，消除零散的 `if *material == ...` 判断。
- 更新 `sections(kind)`：
  - `CueKind::Snooker` 改为真正的**一体通杆**（移除中段分体铜环）；
  - 更新 `Chinese`、`American`、`Break`、`Jump` 的车削分段。
- 在 `cue.rs` 的 `#[cfg(test)] mod tests` 中补充断言：
  - 所有 `CueKind::ALL` 满足 `sections(kind).len() <= 24`；
  - 斯诺克球杆从 `BUTT_START` 到 `1.44` 之间无分体金属环（连续一体后把）。

### 步骤 3：编译与单元测试验证
运行：
```powershell
cargo test --workspace
```
确保所有 crate 测试全绿，尤其重点确认：
- `cue::tests::*`
- `cue::snooker::tests::*`
- `cue::styles::tests::*`
- `cue::clearance::tests::*`
- `scene::view_tests::*`

### 步骤 4：实机 3D 渲染与视觉审查（Visual QA）
1. 运行内置 1080p 离线渲染工具：
   ```powershell
   python tools/visual_qa/run.py . review --modes views --quick-views
   ```
   检查 `target/visual-qa/review/` 中的实拍图：
   - `aim.png`、`shaft.png`、`ferrule.png`（中式小头杆）
   - `snooker.png`、`snooker-detail.png`（斯诺克一体小头杆）
   - `american.png`（美式大头杆）
2. 检查开球杆与跳杆：
   - 可运行 `--modes profiles` 查看 `profiles-break.png`、`profiles-snooker.png`，或临时增加一个轻量级的五杆后把/全景巡检视角拍图确认后撤回临时代码（确保不污染 `tools/visual_qa/driver.rs` 的原有改动）。
3. 重点视觉审查清单：
   - **斯诺克**：确认中段分体铜环已彻底消失；白蜡木剑纹自然立体；前把四面插角与后把双层插角（玫瑰木 + 金黄树瘤）过渡自然、无 `z = 371..400 mm` 杂色残留；顶部铭板清晰端正、无锯齿摩尔纹；尾部细铜环与金/枫木细线严丝合缝。
   - **中式小头**：碳纤前肢干净利落；黑檀后把香槟金/珍珠白/鲍鱼贝插角在 GT7 色调映射下清晰不发灰、不过曝；压纹黑皮握把与清漆后把有明显质感区分。
   - **美式大头**：硬枫木前肢纹理温润；雀眼枫木 + 四色木皮黑檀尖辨识度高；黑白点爱尔兰亚麻缠线远近无闪烁摩尔纹；后袖窗格与象牙白尾帽协调。
   - **开球杆**：碳纤斜纹 + 古铜力量折线力量感强；防滑运动握把质感清晰，与双古铜环风格统一。
   - **跳杆**：短小干练，枫木前肢 + 快拆接头 + 火焰枫木飞镖插角 + 微滚花握把层次分明。
   - **全局一致性**：确认桌面布料、台球高光/反射、灯光、阴影与帧率均未发生不期望的变化。

### 步骤 5：迭代微调与收尾
- 根据实机渲染图微调插角比例、线条抗锯齿宽度、色彩饱和度（特别留意 GT7 色调映射下亮金/象牙色不过曝、暗黑檀不死黑）。
- 重新运行 `cargo test --workspace` 与最终一轮 `views` 截图确认。
- 检查 `git status` / `git diff`，确认没有修改着色器/光照/画质文件，也没有残留临时脚本或垃圾文件。
