"""検出の試験に使う文字の画像を作る (黒地に白、1080p での実寸)。
名前はすべて架空。書体は Noto Sans CJK JP で、ゲームの書体そのものではない。
  python tests/hud/make.py  (要 Pillow, fonts-noto-cjk)
"""
import re
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

FONT = "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"
ITEMS = {
    # 中央下の通知
    # {} の中は暗い赤で出る相手の名前 (輝度では背景に近い)
    "knock": (24, "ノックダウン: {RAVEN7788} +150"),
    "knock2": (24, "ノックダウン: {みなと}"),
    "knock_old": (24, "{RAVEN7788}をノックダウン"),
    "damage": (24, "与ダメージ: 146"),
    "kill": (24, "{RAVEN7788} を撃破"),
    "assist": (24, "アシスト、RAVEN7788を撃破"),
    "assist_old": (24, "RAVEN7788の撃破をアシスト"),
    # 字幕
    "sub1": (25, "パスファインダー: リングは近い。残り1分を切った。"),
    "sub2": (25, "パスファインダー: 敵がダウン。"),
    "sub3": (25, "レイス: いま撃ってきた部隊のうち、手前にいた"),
    "sub4": (25, "敵をノックダウンしたわ。もう1人を撃破"),
    "sub5": (25, "コースティック: 被験者を撃破"),
    # 右上
    "squads20": (20, "20 部隊残存"),
    "squads19": (20, "19 部隊残存"),
    "squads4": (20, "4 部隊残存"),
    "squads3": (20, "3 部隊残存"),
    # 降下
    "jumpmaster": (23, "okapi_runがジャンプマスターです"),
    "aboard": (22, "ドロップシップ内のプレイヤー: 48"),
    "follow": (24, "OKAPI_RUN に同行中"),
    "unfollow": (22, "ホールド 同行をやめる"),
    "banphase": (30, "BANするレジェンドを選択"),
    # 左下
    "name": (18, "[ABCD] summon_92"),
    "mate": (18, "okapi_run"),
    "bleed": (20, "出血中"),
    # キルログ
    "own": (20, "summon_92"),
    "foe": (20, "raven7788"),
    "foe2": (20, "kestrel41"),
    "foe3": (20, "minnow_08"),
    # 終わりの画面
    "champion": (120, "CHAMPION"),
    "emblem": (46, "CHAMPION"),
    "tabs": (24, "観戦        戦闘データ        リザルト"),
    "tabs31": (30, "ランク        リザルト"),
    "subtabs31": (22, "リザルト                    経験値                    パス"),
    "wiped": (44, "部隊全滅"),
    "won": (52, "チャンピオン"),
    "rank": (19, "部隊の順位"),
    "rank4": (48, "4位"),
    "rank1": (48, "1位"),
    "squadkills": (19, "部隊の合計キル"),
    "spectate": (24, "観戦中"),
}
out = Path(__file__).parent
for name, (size, text) in ITEMS.items():
    f = ImageFont.truetype(FONT, size, index=0)
    x0, y0, x1, y1 = f.getbbox(re.sub("[{}]", "", text))
    im = Image.new("L", (x1 - x0 + 2, y1 - y0 + 2))
    d, x = ImageDraw.Draw(im), 1 - x0
    for i, part in enumerate(re.split("[{}]", text)):
        d.text((x, 1 - y0), part, font=f, fill=70 if i % 2 else 255)
        x += f.getlength(part)
    im.save(out / f"{name}.png", optimize=True)
