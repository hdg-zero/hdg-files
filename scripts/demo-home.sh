#!/usr/bin/env bash
# Crée un dossier personnel de démonstration : essais manuels et captures de la documentation.
# Usage : scripts/demo-home.sh DOSSIER
set -euo pipefail

home="${1:?dossier à créer attendu}"
[[ ! -e "$home" ]] || { echo "Erreur : $home existe déjà" >&2; exit 1; }
mkdir -p "$home"/{Bureau,Documents/Factures,Images/Vacances,Musique,Téléchargements,Vidéos,Modèles,Projets/hdg-files/src} \
    "$home"/.config/{gtk-3.0,hdg-files} "$home"/.local/share

cat > "$home/.config/user-dirs.dirs" <<EOF
XDG_DESKTOP_DIR="\$HOME/Bureau"
XDG_DOCUMENTS_DIR="\$HOME/Documents"
XDG_DOWNLOAD_DIR="\$HOME/Téléchargements"
XDG_MUSIC_DIR="\$HOME/Musique"
XDG_PICTURES_DIR="\$HOME/Images"
XDG_TEMPLATES_DIR="\$HOME/Modèles"
XDG_VIDEOS_DIR="\$HOME/Vidéos"
EOF
root=$(realpath "$home")
printf 'file://%s/Projets\nfile://%s/Images/Vacances Vacances\n' "$root" "$root" \
    > "$home/.config/gtk-3.0/bookmarks"

printf '# Notes de réunion\n\n- Valider le budget 2026\n- Planifier la migration\n' > "$home/Documents/Notes de réunion.md"
printf 'poste,montant\nserveur,120\nlicences,80\n' > "$home/Documents/Budget 2026.csv"
# PDF d'une page par titre : pdf FICHIER TITRE… (accents en échappement octal WinAnsi).
pdf() {
    local file=$1 body='%PDF-1.4' table='' kids='' number=4 lines page
    shift
    object() {
        table+=$(printf '%010d 00000 n ' $((${#body} + 1)))$'\n'
        body+=$'\n'"$1 0 obj$2 endobj"
    }
    for ((page = 0; page < $#; page++)); do kids+="$((number + 2 * page)) 0 R "; done
    object 1 '<</Type/Catalog/Pages 2 0 R>>'
    object 2 "<</Type/Pages/Count $#/Kids[$kids]>>"
    object 3 '<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>'
    for page in "$@"; do
        lines="0.2 0.3 0.4 rg 60 770 475 3 re f BT /F 24 Tf 60 720 Td ($page) Tj ET 0.85 g"
        for ((y = 670; y > 80; y -= 22)); do lines+=" 60 $y $((475 - y * 37 % 130)) 8 re f"; done
        object $number "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents $((number + 1)) 0 R/Resources<</Font<</F 3 0 R>>>>>>"
        object $((number + 1)) "<</Length ${#lines}>>stream"$'\n'"$lines"$'\n'endstream
        number=$((number + 2))
    done
    printf '%s\nxref\n0 %d\n0000000000 65535 f \n%strailer<</Size %d/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n' \
        "$body" $number "$table" $number $((${#body} + 1)) > "$file"
}
pdf "$home/Documents/Contrat.pdf" 'Contrat de maintenance' 'Annexe : niveaux de service'
for i in 1 2 10; do pdf "$home/Documents/Factures/Facture $i.pdf" "Facture $i"; done
printf 'fn main() {\n    println!("bonjour");\n}\n' > "$home/Projets/hdg-files/src/main.rs"
printf '[package]\nname = "exemple"\n' > "$home/Projets/hdg-files/Cargo.toml"
printf 'secret\n' > "$home/.fichier-caché"
head -c 3500000 /dev/zero > "$home/Téléchargements/archlinux.iso"
(cd "$home/Documents" && bsdtar -a -cf "$root/Téléchargements/documents.zip" Factures)
ln -s ../Documents "$home/Bureau/Lien vers Documents"

if command -v convert >/dev/null; then
    palettes=('#0b132b-#5bc0be' '#2d1e2f-#f7b32b' '#05668d-#f0f3bd' '#1b1b3a-#ff7f51' '#132a13-#ecf39e' '#22223b-#c9ada7')
    names=('Aube sur la crête' 'Dunes' 'Lagon' 'Crépuscule' 'Forêt' 'Brume')
    for i in "${!names[@]}"; do
        from=${palettes[$i]%-*} to=${palettes[$i]#*-}
        convert -size 1200x800 "gradient:$from-$to" \
            -fill "$to" -draw "circle $((300 + i * 110)),260 $((300 + i * 110)),340" \
            -fill "$from" -draw "polygon 0,800 0,$((560 - i * 12)) 350,430 640,610 900,$((400 + i * 20)) 1200,600 1200,800" \
            "$home/Images/Vacances/${names[$i]}.jpg"
    done
    cp "$home/Images/Vacances/Lagon.jpg" "$home/Images/Fond d'écran.jpg"
fi
echo "Dossier de démonstration prêt : $home"
