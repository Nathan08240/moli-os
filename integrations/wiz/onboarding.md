# Onboarding : WiZ

1. Les lumières doivent être **sous tension** (interrupteur mural allumé) et sur le même réseau
   que Moli : une ampoule coupée au mur ne répond pas, et Moli la montre hors ligne.
2. Demander : la diffusion du réseau atteint-elle les lumières ? Sinon (Wi-Fi qui filtre la
   diffusion, autre sous-réseau), donner leurs adresses dans `hosts` (une adresse fixe aide), ou
   une diffusion dirigée dans `broadcast` (`192.168.1.255`).
3. Vérifier dans l'appli WiZ que le contrôle local n'est pas coupé (réglages, « Autoriser la
   communication locale ») : sans lui, les lumières ne répondent pas sur le réseau.
4. Aucun secret : l'API locale n'en a pas. Une seule instance suffit pour toutes les lumières.
5. Déclarer `kind = "wiz"` (options facultatives : `hosts`, `discovery`, `broadcast`,
   `poll_secs`) ; `moli-os check-config`, redémarrer.
6. Vérifier : chaque lumière arrive, nommée « Lumière WiZ <fin de l'adresse MAC> », avec les
   points que son module permet (prise : `on` ; blanc réglable : `brightness`, `color_temp` ;
   couleur : `color` en plus). Les nommer et les ranger dans leur pièce dans Moli. Un luminaire
   de plusieurs ampoules se regroupe dans Moli.
7. Tester, humain présent, hors chambre et hors heures calmes : éteindre puis rallumer une
   lumière, changer sa luminosité et son blanc ; vérifier que le tableau de bord montre ce que la
   lumière a fait ; remettre l'état initial.
