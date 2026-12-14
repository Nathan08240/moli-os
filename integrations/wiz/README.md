# WiZ

Pilote natif `crates/moli-wiz`. Une instance = toutes les lumières et prises WiZ qu'elle trouve.

- **Transport** : l'API locale des WiZ, JSON en UDP sur le port 38899, sans cloud, sans compte,
  sans clé. Recherche : `getPilot` envoyé à l'adresse de diffusion (`broadcast`, par défaut
  `255.255.255.255`, sauf `discovery = false`) et aux adresses de `hosts`. Chaque lumière répond
  au port qui l'a interrogée : Moli n'écoute aucun port fixe, rien n'entre en conflit avec
  Home Assistant ou l'appli WiZ.
- **Identité** : l'adresse MAC que la lumière donne dans chaque relevé, jamais son adresse IP
  (une lumière qui change d'adresse reste le même appareil).
- **Ce qu'une lumière sait faire** : lu dans le nom de son module (`getSystemConfig`,
  `moduleName`) : `SOCKET` = prise (`on`), `SHTW` = blanc réglable (`on`, `brightness`,
  `color_temp`), `RGB` = couleur (en plus `color`), sinon lumière variable (`on`, `brightness`),
  jamais plus. Une lumière n'est publiée qu'une fois son module connu. La plage de blancs vient
  de `getModelConfig` (`cctRange`) quand le micrologiciel la donne, sinon 2200 à 6500 K.
- **Relevés** : un `getPilot` par lumière toutes les 5 s (`poll_secs`). Hors ligne après 3
  relevés sans réponse (une ampoule coupée à l'interrupteur) ; les dernières valeurs restent.
- **Ordres** : `setPilot`, que la lumière acquitte (`{"success": true}`) ou refuse (son message
  d'erreur est rendu). Sans acquittement, renvoyé une fois. Puis l'état est relu : c'est ce que
  la lumière répond qui est publié. Luminosité de 10 à 100 % (en dessous, la lumière refuse) ;
  régler la luminosité, le blanc ou la couleur allume la lumière.
- **Sécurité** : l'API locale n'a aucune authentification : tout appareil du réseau peut piloter
  les lumières, le pilote n'y peut rien. Une instance suit 100 lumières au plus.
- **Scènes WiZ** : non pilotées. Une lumière sur une scène publie son état allumé et sa
  luminosité ; son blanc ou sa couleur restent ceux d'avant.

## Vérifié sur du vrai matériel

| Modèle (module) | Micrologiciel | Date | Résultat |
|---|---|---|---|
| Ampoule Tunable White (`ESP26_SHTW_01`), six sur un luminaire | 1.39.4 | 14 déc. 2026 | Trouvées par diffusion, publiées en blanc réglable, plage 2000 à 5000 K lue dans `cctRange` ; luminosité 30 → 60 → 30 % et blanc 2000 → 3000 → 2000 K acquittés et relus |

`fixtures/` : les vraies réponses de cette ampoule (`getPilot`, `getSystemConfig`,
`getModelConfig`), adresse MAC, numéros de maison et de pièce et signal remplacés.
