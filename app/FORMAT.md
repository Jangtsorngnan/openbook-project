# 开放书库交换格式 0.1

一个文件夹对应一本书。最小可用示例见 demo。任何 Agent 或脚本都可以生成下列文件。

~~~text
我的书/
  数据/
    原文/C001.json
    V1/C001.json
    V2/C001.json
    资源/plate.png
~~~

原文采用 UTF-8 JSON 数组，也接受含 blocks 数组的对象，可附整数 order 和章节 title。文件名用 C001、C002 这样补零排序。段号在书内唯一，所有译本沿用。标题用 heading，正文用 paragraph，另支持 quote、list、table、caption、note、figure、gap。复杂表格只显示其文本。图块 asset 路径相对于书目录，图片放在 数据/资源 内。

~~~json
[{"id":"C001-B0001","kind":"heading","level":1,"text":"A Letter"},{"id":"C001-B0002","kind":"paragraph","text":"It rains."}]
~~~

译本用同名文件，格式为段号到译文的映射。

~~~json
{"C001-B0001":"一封信","C001-B0002":"下雨了。"}
~~~

每次导入选一个译本，可将其他版本作为另一个书目导入。缺译段显示原文。注码请保留 [^编号] 及其位置和顺序。本版保留原始注码，未做跨章注释跳转。导入时报告旧稿注码差异，不改原稿。编辑时会检查被改段落的注码。术语库、进度、清洗材料和交付文件都不参与导入。

## 书架与版次

本机项目可在 数据/项目.json 写 title、author、start 和默认 edition。书架优先使用 数据/资源/封面.jpg，也接受同名 png、webp、jpeg 和静态 svg。建议竖版 8∶11。缺图时套用固定封面样式。

数字版从上一版完整复制，再在本版覆盖改动。旧的局部版本读取或导入时按段回退。命名版本独立读取。本机个人改图保存在浏览器中，不写回原图。


### 书目语言

`数据/项目.json` 中的 `source_language` 表示原文；`target_language` 是旧书的默认译文语言，`edition_languages` 可按既有译本目录名覆盖。语言码使用 ISO 639/BCP47；不识别/未知值不展示。只继承同语言的数字版本。站内单版导入仅保留该版语言。

`/api/books` 每项及 `/api/book/{key}` 都提供 `source_language`（字符串或 null）、`translation_languages`（实际可读译文语言去重数组）、`edition_languages`（现存译本的已知语言映射）。空稿可保留版次和语言映射，但不计入可读语言数组；只有原文时合成的兼容版次 V1 不算译本。旧版客户端可忽略新字段。
