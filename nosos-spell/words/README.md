# Word lists

The spell checker reads these lists. They are in the format of Hunspell, packed with gzip and otherwise unchanged. The license files here ship with them. The lists themselves are in the public repository of Nosos: <https://github.com/Hamza-Labs-Core/Nosos/tree/main/nosos-spell/words>.

| List | From | License |
|---|---|---|
| `en-US`, `en-GB` | SCOWL by Kevin Atkinson, `en_US` and `en_GB-ise`, version 2020.12.07, <http://wordlist.sourceforge.net> (UTF-8 files of <https://github.com/wooorm/dictionaries>) | Permissive: SCOWL and the BSD-style Ispell license. `en-US-LICENSE.txt`, `en-GB-LICENSE.txt` |
| `ar` | Ayaspell by Mohamed Kebdani and Taha Zerrouki, <https://ayaspell.sourceforge.net> (the files of <https://github.com/LibreOffice/dictionaries>, folder `ar`) | Offered under GPL 2.0, LGPL 2.1 or MPL 1.1. Used here under **MPL 1.1**. `ar-COPYING.txt`, `ar-MPL-1.1.txt` |

To read one: `gzip -dc ar.dic.gz`. The packed file is the source form of the list.
