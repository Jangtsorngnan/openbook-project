# 校对模型盲测（离线草案）
48 组独立创作 EN→ZH 微型案例，29 严重错误、5 轻微错误、14 干净对照。术语为测试局部规则，参考译文仅为可接受例，不是唯一标准。尚需独立人工核标。**不要将 gold.json 发给模型。**

## 生产协议
`python benchmark.py build blind` 生成逐段、2k、5k、8k 四组，固定相同洗牌顺序，按 UTF-8 字节/3 粗估 token（非供应商 tokenizer）。将 batch-xxx.txt 送给同一候选模型，保存对应 JSON 至 results/2000/batch-xxx.json；可直接保存 production `reviewed/report/edits`，也可保存兼容 OpenAI 响应 choices[0].message.content 为 JSON 字符串。评分：
`python benchmark.py score blind/2000 results/2000 --input-price 0.3 --output-price 0.6`
价格仅为命令示例，每百万 token 同一货币；不要将示例价格当实时报价。usage 接受 input_tokens/output_tokens 或 prompt_tokens/completion_tokens，字段冲突、非对象、缺失/非法值不形成完整成本；无实测 usage 或价格则 cost=null。实际计费 token 比估算重要。

结构验证严格要求 reviewed 唯一且恰好覆盖本批全部 ID、edits 唯一且只改授权 ID、完整非空 report/text、无未知字段、无显式截断/工具调用。整批格式不合规不计为有效；结构覆盖与模型语义分开。严重错误被修改比例只是候选覆盖下界，不表示已经纠正；report 不自动分类，不把自报审阅当质量。干净段误改率按有效已审干净段计算，结构不完整时不能比较为完整成绩。人工盲审用 --judgments JSON，以 batch-001:C001 为键标记 accept/reject（判断修正是否正确且没有新错）；未判断语义 precision=null，并同时报告人工评判覆盖率。

## 实验性问题类别协议
`python benchmark.py build experimental --schema issues`，评分时也指定 --schema issues。items/issues 仅诊断实验，不是阅读器接口；按问题 code 与标注比较的类别 precision/recall 不能等同语义准确性。人工判断键为 batch-001:C001:0（问题序号从0开始）。

## 比较与自测
逐段、2k、5k、8k使用完全相同金标和固定洗牌顺序，建议同一模型/批次重复至少两次，记录实际模型版本、温度和计费 token。微型集 5k/8k 可能均只有一批，不能据此比较两档长上下文质量；需要另行补篇幅更长且人工核标的公开素材。
`python benchmark.py self-test` 验证两种协议的金标回放和无效 usage/重复 ID 拒绝，无模型调用，不是模型成绩。

