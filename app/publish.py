"""从主仓导出可分享的程序。仅包含已提交文件。"""
from pathlib import Path
import argparse
import subprocess

root = Path(__file__).resolve().parents[1]
if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--upload", action="store_true")
    args = parser.parse_args()
    if not (root / ".git").exists():
        raise SystemExit("请在 OpenBook Project 的 Git 工作区运行。")
    if args.upload:
        subprocess.run(["git", "push", "origin", "main"], cwd=root, check=True)
    else:
        subprocess.run(["git", "archive", "--prefix=openbook-project/",
                        "-o", "app/openbook-project.zip", "HEAD"], cwd=root, check=True)
