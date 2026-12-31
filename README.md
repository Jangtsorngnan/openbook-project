<p align="center"><img src="app/web/icon.svg" width="88" height="88" alt=""></p>
<h1 align="center">OpenBook Project</h1>
<p align="center">读译文，随时对照原文。不满意这句翻译？自己改，或让你的 Agent 帮忙。</p>
<p align="center">
  <a href="https://github.com/Jangtsorngnan/openbook-project/releases/tag/v0.2.1-dev.16"><strong>下载程序</strong></a>
  · <a href="https://github.com/Jangtsorngnan/openbook-public-library">公版书库</a>
  · <a href="#一句话接入-agent">接入 Agent</a>
  · <a href="Skill/SKILL.md">Skill</a>
  · <a href="https://github.com/Jangtsorngnan/openbook-project/archive/refs/heads/main.zip">源码</a>
</p>

<p align="center"><img src="docs/screenshots/bookshelf.png" width="80%" alt="真实公版书架，封面、书名、作者与原译语言"></p>
<details>
<summary>更多展示</summary>
<p align="center"><img src="docs/screenshots/workbench.png" width="80%" alt="《克苏鲁的呼唤》划选译文，右侧标出对应原文的大致范围"></p>
<p align="center">划选「无知的宁静小岛」，在右侧找到对应的英文句子。</p>
<p align="center"><img src="docs/screenshots/public-390.png" width="29%" alt="手机网页公共书架"><img src="docs/screenshots/private-390.png" width="29%" alt="手机网页私人书架"><img src="docs/screenshots/list-390.png" width="29%" alt="手机网页列表视图"></p>
<p align="center">公共书架找书 · 私人书架续读 · 列表浏览</p>
<p align="center"><img src="docs/screenshots/mobile-reading.png" width="32%" alt="手机网页端纯读模式"><img src="docs/screenshots/word-cover.png" width="32%" alt="真实公版书《克苏鲁的呼唤》的 Word 扉页"></p>
<p align="center">手机阅读 · Word 成书</p>
</details>

## 开始阅读

Windows 用户下载解压后，双击「启动.bat」。[其他平台](app/RELEASE.md)

- **找书**　在「公共」打开一本书。星号只收藏书目。选好私人目录后，本站书点「存到书库」，订阅书点「获取」。
- **读自己的书**　在「私人」选择本地书库。[书稿格式](app/FORMAT.md)支持多种语言，每种语言可有多个译本。Web 开发版还可[从六个文库导入中、日、德文原文](docs/LIBRARIES.md#已支持的书源)。
- **一起改译文**　在工作台校订，想分享时再提交。支持[社区协作](docs/COMMUNITY.md)的站点还可以求书、认领和投稿。

## 一句话接入 Agent

复制给自己的 Agent，即可请它帮你安装和接入。

```text
请接入 OpenBook（https://github.com/Jangtsorngnan/openbook-project），先读 AGENTS.md，帮我安装并打开阅读器，连接我指定的本地书库。需要翻译时按项目 Skill 处理，未经我同意不要上传书稿。
```

已有原文？在 Web 开发版打开书，点「仅原文」选好目标语言，再点「复制 Agent 指令」。指令会带上书库相对路径，译完刷新书架就能对照读。

<details>
<summary>版本与项目文档</summary>

[已发布预览 dev.16](https://github.com/Jangtsorngnan/openbook-project/releases/tag/v0.2.1-dev.16) · [开发构建](https://github.com/Jangtsorngnan/openbook-project/actions/workflows/build-reader.yml) · [历史发布](https://github.com/Jangtsorngnan/openbook-project/releases)

文库导入和「仅原文」指令已在本地 Web 开发版 `0.2.1-dev.25` 验证。原生端 `dev.17+33` 已通过自动测试并生成 [iOS（未签名）／Android 临时安装包](https://github.com/Jangtsorngnan/openbook-project/actions/runs/53031462923)，真机待验。

[安装](app/RELEASE.md) · [部署与 Agent 接入](app/README.md#外部-agent-接入) · [文库与书架](docs/LIBRARIES.md) · [贡献指南](CONTRIBUTING.md) · [待办](TODO.md) · [已完成](DONE.md)

</details>

<p align="center"><a href="LICENSE">MITNC-1.0</a></p>

<p align="center">
  <a href="https://github.com/Jangtsorngnan"><img src="docs/owner-profile.svg" width="136" alt="Jangtsorngnan"></a>
  <img src="docs/along-profile.svg" width="136" alt="ChatGPT 阿龙">
  <a href="https://github.com/Virginids-Cavendish"><img src="docs/contributor-profile.svg" width="136" alt="Virginids-Cavendish"></a>
</p>
