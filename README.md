<p align="center"><img src="app/web/icon.svg" width="88" height="88" alt=""></p>
<h1 align="center">OpenBook Project</h1>
<p align="center">打开一本书，读译文，随时对照原文。不满意译文？我们一起来改。</p>
<p align="center">
  <a href="https://github.com/Jangtsorngnan/openbook-project/releases/tag/v0.2.1-dev.16"><strong>下载程序</strong></a>
  · <a href="https://github.com/Jangtsorngnan/openbook-public-library">公版书库</a>
  · <a href="Skill/SKILL.md">Skill</a>
  · <a href="https://github.com/Jangtsorngnan/openbook-project/archive/refs/heads/main.zip">源码</a>
</p>

源于我的外文阅读经验。我设计了翻译 Skill，借助 AI Agent 与 ChatGPT 实现：打开即可读，随时对照原文、校订译文。

<p align="center"><img src="docs/screenshots/bookshelf.png" width="80%" alt="真实公版书架，封面、书名、作者与原译语言"></p>
<details>
<summary>更多展示</summary>
<p align="center"><img src="docs/screenshots/public-390.png" width="29%" alt="手机网页公共书架"><img src="docs/screenshots/private-390.png" width="29%" alt="手机网页私人书架"><img src="docs/screenshots/list-390.png" width="29%" alt="手机网页列表视图"></p>
<p align="center">公共书架找书 · 私人书架续读 · 列表浏览</p>
<p align="center"><img src="docs/screenshots/workbench.png" width="80%" alt="划选译文词句，右侧近似定位对应原文"></p>
<p align="center">选中文字，定位原文。</p>
<p align="center"><img src="docs/screenshots/mobile-reading.png" width="32%" alt="手机网页端纯读模式"><img src="docs/screenshots/word-cover.png" width="32%" alt="真实公版书《克苏鲁的呼唤》的 Word 扉页"></p>
<p align="center">手机阅读 · Word 成书</p>
</details>

## 开始使用

1. **下载程序**：从 [已发布预览](https://github.com/Jangtsorngnan/openbook-project/releases/tag/v0.2.1-dev.16) 下载对应平台安装包；Windows 解压后双击「启动.bat」。[开发构建](https://github.com/Jangtsorngnan/openbook-project/actions/workflows/build-reader.yml) · [安装说明](app/RELEASE.md)
2. **找书（可选）**：程序内置示例书。打开「公共」找书，获取到私人书架即可离线读；需要自己的书源时，在「私人」导入或添加订阅。搜索旁的「更多」可切换封面与列表。[部署与书库选择](app/README.md)

## 一句话接入 Agent

把下面的话复制给能访问你设备或 OpenBook 服务的 Agent，即可按项目文档接入，无需配置内置 AI。

```text
请接入 OpenBook：https://github.com/Jangtsorngnan/openbook-project
先阅读 AGENTS.md，按指引使用 Skill 和我的书库；需要时安装并验证阅读器。协助我阅读、翻译和校订，将通过校验的书稿保存为 OpenBook 支持的格式。使用你自己的模型，不自动上传我的书稿。
```

[Skill](Skill/SKILL.md) · [阅读与 Agent 接入说明](app/README.md#外部-agent-接入)

## 书库如何运作

读书、翻译和校订都可以留在自己的设备上，想分享时再通过 Git 贡献书稿。公共书架默认读本站公开书库，不可用则自动回退 GitHub 或已配置的 Gitee；也可主动选择订阅来源。私人书架属于自己的设备，两边都不可用时公共为空，已获取的书仍可离线阅读。

[公版目录](https://github.com/Jangtsorngnan/openbook-public-library/blob/main/catalog.json) · [贡献指南](CONTRIBUTING.md) · [待办](TODO.md) · [已完成](DONE.md) · [社区规划](docs/COMMUNITY.md)

当前 Rust 开发版：0.2.1-dev.23（原生端 dev.16） · 已发布预览：dev.16 · [历史发布](https://github.com/Jangtsorngnan/openbook-project/releases)

项目许可：[MITNC-1.0](LICENSE)。

<p align="center">
  <a href="https://github.com/Jangtsorngnan"><img src="docs/owner-profile.svg" width="136" alt="Jangtsorngnan"></a>
  <img src="docs/along-profile.svg" width="136" alt="ChatGPT 阿龙">
  <a href="https://github.com/Virginids-Cavendish"><img src="docs/contributor-profile.svg" width="136" alt="Virginids-Cavendish"></a>
</p>
