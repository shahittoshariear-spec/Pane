import re
from pathlib import Path

path = Path('ui/main.slint')
text = path.read_text(encoding='utf-8')

pattern = re.compile(r'^(\s*font-size:\s*)([^;\n]+)(;)\s*$', re.MULTILINE)

def replace(match):
    prefix, value, semicolon = match.groups()
    if 'PaneTheme.text-scale' in value:
        return match.group(0)
    return f'{prefix}({value.strip()}) * PaneTheme.text-scale{semicolon}'

updated, count = pattern.subn(replace, text)
path.write_text(updated, encoding='utf-8')
print(f'updated {count} font-size declarations')
