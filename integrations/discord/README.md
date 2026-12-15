# Discord (notifications dans un salon)

- Moli envoie ses notifications dans un salon Discord par le **webhook** du salon : un appel HTTPS
  sortant vers `discord.com`, sans bot, sans relais, sans appli Moli. L'appli Discord du téléphone
  montre les messages comme n'importe quel message du salon.
- Un appareil « Discord » par instance, avec un point `push` en écriture, comme un téléphone de l'appli
  Moli : le canal `telephone` des automatismes et les rappels de l'assistant le trouvent sans rien
  changer ailleurs. Le texte s'écrit « Titre », un saut de ligne, puis le message ; une seule ligne
  devient le message, titré « Moli ». Il part en *embed* (titre, texte).
- Secret `webhook` : l'adresse du webhook (`https://discord.com/api/webhooks/<id>/<jeton>`), le jeton
  est dedans. Jamais dans `moli.toml`, jamais dans un message d'erreur. Seule une adresse de
  `discord.com` (ou `discordapp.com`) est acceptée : le jeton ne part vers aucun autre hôte.
- Au démarrage : le webhook est lu (`GET`) ; un refus (supprimé, jeton faux) arrête le pilote jusqu'à
  ce qu'une personne en range un autre et redémarre.
- Un plafond par instance (`per_minute`, 5 par défaut ; `per_hour`, 30 par défaut) : au-delà, le
  message est refusé et journalisé.
- Un refus pendant les envois (4xx) arrête les envois jusqu'au redémarrage. La limite de débit de
  Discord (429), une panne réseau ou une erreur 5xx ne font échouer que le message en cours.
- Personne n'est mentionné : `allowed_mentions` vide, un « @everyone » dans un message reste du texte.
  Titre coupé à 256 caractères et message à 4 000, avec « … ».
- `username` (facultatif) : le nom qui signe les messages, celui du webhook sinon.
- Pas d'image jointe pour l'instance : le texte part seul.
