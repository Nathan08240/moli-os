# Onboarding : Discord

1. Sur un serveur Discord de la personne, un salon privé pour la maison (seuls les membres du foyer y
   ont accès).
2. Paramètres du salon > Intégrations > Webhooks > Nouveau webhook, un nom (« Moli »), puis
   « Copier l'URL du webhook ».
3. Secret, rangé par un tube, jamais collé dans une conversation :
   `moli-os secrets set <instance> webhook`.
4. Déclarer `kind = "discord"`. Options facultatives : `username` (le nom qui signe), `per_minute` et
   `per_hour` (plafond, 5 et 30 par défaut). `moli-os check-config`.
5. Redémarrer, puis tester : une commande `push` avec « Essai », puis un automatisme avec le canal
   `telephone`.
6. Les notifications du téléphone : dans l'appli Discord, régler le salon sur « Tous les messages ».
7. Webhook refusé (supprimé dans Discord) : en créer un autre, le ranger (étape 3), redémarrer.
