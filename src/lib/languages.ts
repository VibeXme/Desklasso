/**
 * The app is written in English. In another language, the texts below are swapped on the page as
 * they appear, so components stay plain. A text that is missing here stays English.
 */
export const LANGUAGES = {
  en: "English",
  es: "Español",
  pt: "Português (Brasil)",
  fr: "Français",
  de: "Deutsch",
  hi: "हिन्दी",
} as const;
export type Language = keyof typeof LANGUAGES;

// Older web views have no Object.hasOwn.
const has = (object: object, key: string) => Object.prototype.hasOwnProperty.call(object, key);
const ORDER = ["es", "pt", "fr", "de", "hi"] as const;

/** English, then Spanish, Portuguese, French, German and Hindi. Leave "" where nobody has translated a text yet: it stays English. */
export const TEXTS: Record<string, readonly [string, string, string, string, string]> = {
  // Navigation
  "Connect": ["Conectar", "Conectar", "Connexion", "Verbinden", "कनेक्ट"],
  "Host": ["Compartir", "Hospedar", "Héberger", "Hosten", "होस्ट"],
  "Friends": ["Amigos", "Amigos", "Amis", "Freunde", "दोस्त"],
  "Appearance": ["Apariencia", "Aparência", "Apparence", "Aussehen", "रूप"],
  "Settings": ["Ajustes", "Configurações", "Paramètres", "Einstellungen", "सेटिंग्स"],
  "Close": ["Cerrar", "Fechar", "Fermer", "Schließen", "बंद करें"],
  "Done": ["Listo", "Concluído", "Terminé", "Fertig", "हो गया"],
  "Cancel": ["Cancelar", "Cancelar", "Annuler", "Abbrechen", "रद्द करें"],
  "Save": ["Guardar", "Salvar", "Enregistrer", "Speichern", "सहेजें"],
  "Saved": ["Guardado", "Salvo", "Enregistré", "Gespeichert", "सहेजा गया"],
  "Copy": ["Copiar", "Copiar", "Copier", "Kopieren", "कॉपी करें"],
  "Copied": ["Copiado", "Copiado", "Copié", "Kopiert", "कॉपी हो गया"],
  "Paste": ["Pegar", "Colar", "Coller", "Einfügen", "पेस्ट करें"],
  "Refresh": ["Actualizar", "Atualizar", "Actualiser", "Aktualisieren", "रीफ़्रेश करें"],
  "Remove": ["Quitar", "Remover", "Retirer", "Entfernen", "हटाएँ"],
  "Later": ["Más tarde", "Mais tarde", "Plus tard", "Später", "बाद में"],
  "Allow": ["Permitir", "Permitir", "Autoriser", "Zulassen", "अनुमति दें"],
  "Deny": ["Rechazar", "Recusar", "Refuser", "Ablehnen", "मना करें"],
  "Don’t allow": ["No permitir", "Não permitir", "Ne pas autoriser", "Nicht zulassen", "अनुमति न दें"],
  "Accept": ["Aceptar", "Aceitar", "Accepter", "Annehmen", "स्वीकार करें"],
  "Decline": ["Rechazar", "Recusar", "Refuser", "Ablehnen", "अस्वीकार करें"],
  "Automatic": ["Automático", "Automático", "Automatique", "Automatisch", "अपने आप"],
  "Online": ["En línea", "On-line", "En ligne", "Online", "ऑनलाइन"],
  "Offline": ["Sin conexión", "Off-line", "Hors ligne", "Offline", "ऑफ़लाइन"],
  "Ready": ["Listo", "Pronto", "Prêt", "Bereit", "तैयार"],
  "You": ["Tú", "Você", "Vous", "Du", "आप"],

  // Connect page
  "Connect to a computer": ["Conectarse a un ordenador", "Conectar a um computador", "Se connecter à un ordinateur", "Mit einem Computer verbinden", "किसी कंप्यूटर से कनेक्ट करें"],
  "My devices": ["Mis dispositivos", "Meus dispositivos", "Mes appareils", "Meine Geräte", "मेरे डिवाइस"],
  "Same account, no code needed": ["Misma cuenta, sin código", "Mesma conta, sem código", "Même compte, sans code", "Gleiches Konto, kein Code nötig", "एक ही खाता, कोड की ज़रूरत नहीं"],
  "Sign in on your other PC to see it here.": ["Inicia sesión en tu otro PC para verlo aquí.", "Entre na conta no seu outro PC para vê-lo aqui.", "Connectez-vous sur votre autre PC pour le voir ici.", "Melde dich auf deinem anderen PC an, um ihn hier zu sehen.", "अपने दूसरे PC पर साइन इन करें, वह यहाँ दिखेगा।"],
  "Ready to connect": ["Listo para conectar", "Pronto para conectar", "Prêt à se connecter", "Bereit zum Verbinden", "कनेक्ट होने के लिए तैयार"],
  "Not hosting right now": ["Ahora no está compartiendo", "Não está hospedando agora", "N’héberge pas en ce moment", "Hostet gerade nicht", "अभी होस्ट नहीं कर रहा"],
  "This computer": ["Este ordenador", "Este computador", "Cet ordinateur", "Dieser Computer", "यह कंप्यूटर"],
  "Share a link or QR code": ["Comparte un enlace o código QR", "Compartilhe um link ou código QR", "Partagez un lien ou un code QR", "Teile einen Link oder QR-Code", "लिंक या QR कोड शेयर करें"],
  "Share": ["Compartir", "Compartilhar", "Partager", "Teilen", "शेयर करें"],
  "All": ["Todos", "Todos", "Tous", "Alle", "सभी"],
  "Favorites": ["Favoritos", "Favoritos", "Favoris", "Favoriten", "पसंदीदा"],
  "Reconnect": ["Reconectar", "Reconectar", "Se reconnecter", "Neu verbinden", "फिर से कनेक्ट करें"],
  "Join a friend": ["Unirse a un amigo", "Entrar com um amigo", "Rejoindre un ami", "Einem Freund beitreten", "दोस्त से जुड़ें"],
  "Join with an invite link or code": ["Únete con un enlace o código de invitación", "Entre com um link ou código de convite", "Rejoignez avec un lien ou un code d’invitation", "Mit Einladungslink oder Code beitreten", "न्योते के लिंक या कोड से जुड़ें"],
  "Invite link or code": ["Enlace o código de invitación", "Link ou código de convite", "Lien ou code d’invitation", "Einladungslink oder Code", "न्योते का लिंक या कोड"],
  "Invite link": ["Enlace de invitación", "Link de convite", "Lien d’invitation", "Einladungslink", "न्योते का लिंक"],
  "Scan QR": ["Escanear QR", "Ler QR", "Scanner le QR", "QR scannen", "QR स्कैन करें"],
  "Join": ["Unirse", "Entrar", "Rejoindre", "Beitreten", "जुड़ें"],
  "Join stream": ["Unirse a la transmisión", "Entrar na transmissão", "Rejoindre le flux", "Stream beitreten", "स्ट्रीम से जुड़ें"],
  "Viewer mode": ["Modo de vista", "Modo de exibição", "Mode d’affichage", "Anzeigemodus", "देखने का तरीका"],
  "Windowed": ["En ventana", "Em janela", "Fenêtré", "Fenster", "विंडो में"],
  "Fullscreen": ["Pantalla completa", "Tela cheia", "Plein écran", "Vollbild", "पूरी स्क्रीन"],
  "Available hosts": ["Equipos disponibles", "Hosts disponíveis", "Hôtes disponibles", "Verfügbare Hosts", "उपलब्ध होस्ट"],
  "Looking for hosts…": ["Buscando equipos…", "Procurando hosts…", "Recherche d’hôtes…", "Hosts werden gesucht…", "होस्ट खोजे जा रहे हैं…"],
  "No hosts found": ["No se encontraron equipos", "Nenhum host encontrado", "Aucun hôte trouvé", "Keine Hosts gefunden", "कोई होस्ट नहीं मिला"],
  "Connecting…": ["Conectando…", "Conectando…", "Connexion…", "Verbindung wird hergestellt…", "कनेक्ट हो रहा है…"],
  "Rejoin last stream": ["Volver a la última transmisión", "Voltar à última transmissão", "Rejoindre le dernier flux", "Letztem Stream wieder beitreten", "पिछली स्ट्रीम से फिर जुड़ें"],
  "Waiting for the host. Both screens must show the same number:": ["Esperando al otro equipo. Ambas pantallas deben mostrar el mismo número:", "Aguardando o host. As duas telas devem mostrar o mesmo número:", "En attente de l’hôte. Les deux écrans doivent afficher le même nombre :", "Warten auf den Host. Beide Bildschirme müssen dieselbe Zahl zeigen:", "होस्ट का इंतज़ार है। दोनों स्क्रीन पर एक ही नंबर दिखना चाहिए:"],
  "Waiting for the first picture…": ["Esperando la primera imagen…", "Aguardando a primeira imagem…", "En attente de la première image…", "Warten auf das erste Bild…", "पहली तस्वीर का इंतज़ार है…"],

  // Host page
  "Host this PC": ["Compartir este PC", "Hospedar este PC", "Héberger ce PC", "Diesen PC hosten", "इस PC को होस्ट करें"],
  "Start hosting": ["Empezar a compartir", "Começar a hospedar", "Commencer l’hébergement", "Hosten starten", "होस्ट करना शुरू करें"],
  "Stop hosting": ["Dejar de compartir", "Parar de hospedar", "Arrêter l’hébergement", "Hosten beenden", "होस्ट करना बंद करें"],
  "Home network or internet": ["Red doméstica o internet", "Rede doméstica ou internet", "Réseau domestique ou internet", "Heimnetz oder Internet", "घर का नेटवर्क या इंटरनेट"],
  "Monitor to share": ["Pantalla que compartir", "Monitor para compartilhar", "Écran à partager", "Zu teilender Bildschirm", "शेयर करने वाला मॉनिटर"],
  "Refresh monitors": ["Actualizar pantallas", "Atualizar monitores", "Actualiser les écrans", "Bildschirme aktualisieren", "मॉनिटर रीफ़्रेश करें"],
  "Match the viewer’s screen": ["Igualar la pantalla del invitado", "Igualar à tela de quem assiste", "Adapter à l’écran du spectateur", "An Bildschirm des Zuschauers anpassen", "देखने वाले की स्क्रीन से मिलाएँ"],
  "Resize to one viewer’s screen": ["Ajusta el tamaño a la pantalla de un invitado", "Ajusta à tela de um espectador", "Redimensionne pour l’écran d’un spectateur", "Passt die Größe an einen Zuschauer an", "एक देखने वाले की स्क्रीन के हिसाब से बदलें"],
  "Extra display": ["Pantalla adicional", "Tela extra", "Écran supplémentaire", "Zusätzlicher Bildschirm", "अतिरिक्त डिस्प्ले"],
  "The viewer’s device becomes another screen of this PC while they watch": ["El dispositivo del invitado se convierte en otra pantalla de este PC mientras mira", "O dispositivo de quem assiste vira outra tela deste PC enquanto assiste", "L’appareil du spectateur devient un autre écran de ce PC pendant qu’il regarde", "Das Gerät des Zuschauers wird ein weiterer Bildschirm dieses PCs, solange er zusieht", "देखने वाले का डिवाइस, देखते समय, इस PC की एक और स्क्रीन बन जाता है"],
  "Get driver": ["Obtener controlador", "Obter driver", "Obtenir le pilote", "Treiber holen", "ड्राइवर लें"],
  "Download driver": ["Descargar controlador", "Baixar driver", "Télécharger le pilote", "Treiber herunterladen", "ड्राइवर डाउनलोड करें"],
  "Host-only input": ["Solo yo controlo", "Só o host controla", "Contrôle réservé à l’hôte", "Nur Host steuert", "सिर्फ़ होस्ट का कंट्रोल"],
  "Guests only watch": ["Los invitados solo miran", "Os convidados só assistem", "Les invités regardent seulement", "Gäste sehen nur zu", "मेहमान सिर्फ़ देखेंगे"],
  "Always available": ["Siempre disponible", "Sempre disponível", "Toujours disponible", "Immer verfügbar", "हमेशा उपलब्ध"],
  "Your devices and friends can start a session": ["Tus dispositivos y amigos pueden iniciar una sesión", "Seus dispositivos e amigos podem iniciar uma sessão", "Vos appareils et amis peuvent lancer une session", "Deine Geräte und Freunde können eine Sitzung starten", "आपके डिवाइस और दोस्त सेशन शुरू कर सकते हैं"],
  "Guest controller only": ["Invitados solo con mando", "Convidados só com controle", "Manette seule pour les invités", "Gäste nur mit Controller", "मेहमान सिर्फ़ कंट्रोलर से"],
  "No keyboard or mouse": ["Sin teclado ni ratón", "Sem teclado nem mouse", "Ni clavier ni souris", "Keine Tastatur oder Maus", "कीबोर्ड या माउस नहीं"],
  "Quality": ["Calidad", "Qualidade", "Qualité", "Qualität", "क्वालिटी"],
  "Preset": ["Perfil", "Predefinição", "Préréglage", "Voreinstellung", "प्रीसेट"],
  "Connection": ["Conexión", "Conexão", "Connexion", "Verbindung", "कनेक्शन"],
  "Hosting": ["Compartiendo", "Hospedando", "Hébergement", "Hosten", "होस्टिंग"],
  "Live": ["En directo", "Ao vivo", "En direct", "Live", "लाइव"],
  "Waiting for a viewer": ["Esperando a un invitado", "Aguardando alguém", "En attente d’un spectateur", "Warten auf Zuschauer", "देखने वाले का इंतज़ार"],
  "Invite": ["Invitación", "Convite", "Invitation", "Einladung", "न्योता"],
  "The link joins at once. The code asks you first.": ["El enlace entra al momento. El código te pregunta antes.", "O link entra na hora. O código pergunta a você antes.", "Le lien entre aussitôt. Le code vous demande d’abord.", "Der Link tritt sofort bei. Der Code fragt dich zuerst.", "लिंक से तुरंत जुड़ते हैं। कोड पहले आपसे पूछता है।"],
  "Copy invite link": ["Copiar enlace de invitación", "Copiar link de convite", "Copier le lien d’invitation", "Einladungslink kopieren", "न्योते का लिंक कॉपी करें"],
  "Code copied": ["Código copiado", "Código copiado", "Code copié", "Code kopiert", "कोड कॉपी हो गया"],
  "One-time link, or join in a browser": ["Enlace de un solo uso, o entrar desde el navegador", "Link de uso único, ou entrar pelo navegador", "Lien à usage unique, ou rejoindre dans un navigateur", "Einmal-Link oder im Browser beitreten", "एक बार का लिंक, या ब्राउज़र में जुड़ें"],
  "One-time link": ["Enlace de un solo uso", "Link de uso único", "Lien à usage unique", "Einmal-Link", "एक बार का लिंक"],
  "They can only watch.": ["Solo puede mirar.", "Só pode assistir.", "Il peut seulement regarder.", "Nur Zusehen ist möglich.", "वे सिर्फ़ देख सकते हैं।"],
  "Expires after": ["Caduca en", "Expira em", "Expire après", "Läuft ab nach", "इसके बाद खत्म"],
  "15 minutes": ["15 minutos", "15 minutos", "15 minutes", "15 Minuten", "15 मिनट"],
  "1 hour": ["1 hora", "1 hora", "1 heure", "1 Stunde", "1 घंटा"],
  "1 day": ["1 día", "1 dia", "1 jour", "1 Tag", "1 दिन"],
  "Create link": ["Crear enlace", "Criar link", "Créer un lien", "Link erstellen", "लिंक बनाएँ"],
  "New link": ["Enlace nuevo", "Novo link", "Nouveau lien", "Neuer Link", "नया लिंक"],
  "Copied. It works for one person.": ["Copiado. Sirve para una persona.", "Copiado. Serve para uma pessoa.", "Copié. Il marche pour une personne.", "Kopiert. Er gilt für eine Person.", "कॉपी हो गया। यह एक व्यक्ति के लिए है।"],
  "Guests": ["Invitados", "Convidados", "Invités", "Gäste", "मेहमान"],
  "One at a time": ["De uno en uno", "Um de cada vez", "Un à la fois", "Einer nach dem anderen", "एक बार में एक"],
  "Only I control this PC": ["Solo yo controlo este PC", "Só eu controlo este PC", "Moi seul contrôle ce PC", "Nur ich steuere diesen PC", "सिर्फ़ मैं यह PC चलाऊँ"],
  "Friend": ["Amigo", "Amigo", "Ami", "Freund", "दोस्त"],
  "In control": ["Al mando", "No controle", "Aux commandes", "Steuert", "कंट्रोल में"],
  "Stream details": ["Detalles de la transmisión", "Detalhes da transmissão", "Détails du flux", "Stream-Details", "स्ट्रीम का ब्योरा"],
  "Someone wants to connect": ["Alguien quiere conectarse", "Alguém quer se conectar", "Quelqu’un veut se connecter", "Jemand möchte sich verbinden", "कोई कनेक्ट होना चाहता है"],
  "Their screen shows this number. If it’s different, deny them.": ["Su pantalla muestra este número. Si es distinto, recházalo.", "A tela da pessoa mostra este número. Se for diferente, recuse.", "Son écran affiche ce nombre. S’il est différent, refusez.", "Der andere Bildschirm zeigt diese Zahl. Wenn nicht, lehne ab.", "उनकी स्क्रीन पर यही नंबर है। अलग हो तो मना करें।"],

  // Stream
  "Keyboard": ["Teclado", "Teclado", "Clavier", "Tastatur", "कीबोर्ड"],
  "Mouse": ["Ratón", "Mouse", "Souris", "Maus", "माउस"],
  "Controller": ["Mando", "Controle", "Manette", "Controller", "कंट्रोलर"],
  "Controls": ["Controles", "Controles", "Commandes", "Steuerung", "कंट्रोल"],
  "Performance": ["Rendimiento", "Desempenho", "Performances", "Leistung", "परफ़ॉर्मेंस"],
  "Stream": ["Transmisión", "Transmissão", "Flux", "Stream", "स्ट्रीम"],
  "Disconnect": ["Desconectar", "Desconectar", "Déconnecter", "Trennen", "डिस्कनेक्ट करें"],
  "Exit fullscreen": ["Salir de pantalla completa", "Sair da tela cheia", "Quitter le plein écran", "Vollbild beenden", "पूरी स्क्रीन से निकलें"],
  "Direct touch": ["Toque directo", "Toque direto", "Toucher direct", "Direkte Berührung", "सीधा टच"],
  "Shortcut keys": ["Teclas rápidas", "Teclas de atalho", "Raccourcis", "Tastenkürzel", "शॉर्टकट कुंजियाँ"],
  "Chat and voice": ["Chat y voz", "Chat e voz", "Chat et voix", "Chat und Sprache", "चैट और आवाज़"],
  "Steady": ["Estable", "Estável", "Stable", "Stabil", "स्थिर"],
  "Checking": ["Comprobando", "Verificando", "Vérification", "Wird geprüft", "जाँच हो रही है"],
  "Packet loss": ["Pérdida de paquetes", "Perda de pacotes", "Perte de paquets", "Paketverlust", "पैकेट लॉस"],
  "Unstable network": ["Red inestable", "Rede instável", "Réseau instable", "Instabiles Netzwerk", "अस्थिर नेटवर्क"],
  "High ping": ["Ping alto", "Ping alto", "Ping élevé", "Hoher Ping", "ज़्यादा पिंग"],
  "Host is busy": ["El equipo está ocupado", "O host está ocupado", "L’hôte est surchargé", "Host ist ausgelastet", "होस्ट व्यस्त है"],
  "The stream is steady.": ["La transmisión es estable.", "A transmissão está estável.", "Le flux est stable.", "Der Stream läuft stabil.", "स्ट्रीम स्थिर है।"],
  "All measurements": ["Todas las mediciones", "Todas as medições", "Toutes les mesures", "Alle Messwerte", "सभी माप"],
  "Copy diagnostics": ["Copiar diagnóstico", "Copiar diagnóstico", "Copier le diagnostic", "Diagnose kopieren", "डायग्नोस्टिक्स कॉपी करें"],
  "Save as file": ["Guardar como archivo", "Salvar como arquivo", "Enregistrer en fichier", "Als Datei speichern", "फ़ाइल के रूप में सहेजें"],
  "Checking the network…": ["Comprobando la red…", "Verificando a rede…", "Vérification du réseau…", "Netzwerk wird geprüft…", "नेटवर्क की जाँच हो रही है…"],
  "Bitrate cap": ["Límite de bitrate", "Limite de bitrate", "Limite de débit", "Bitraten-Limit", "बिटरेट की सीमा"],
  "Host screen": ["Pantalla del equipo", "Tela do host", "Écran de l’hôte", "Host-Bildschirm", "होस्ट की स्क्रीन"],
  "Keep host shape": ["Mantener proporción", "Manter proporção", "Garder les proportions", "Seitenverhältnis behalten", "होस्ट का आकार रखें"],
  "Stretch to fill": ["Estirar", "Esticar", "Étirer", "Strecken", "फैलाकर भरें"],
  "Lock mouse": ["Bloquear ratón", "Travar mouse", "Verrouiller la souris", "Maus sperren", "माउस लॉक करें"],
  "Unlock mouse": ["Liberar ratón", "Destravar mouse", "Libérer la souris", "Maus freigeben", "माउस अनलॉक करें"],

  // Chat
  "People": ["Personas", "Pessoas", "Personnes", "Personen", "लोग"],
  "Message": ["Mensaje", "Mensagem", "Message", "Nachricht", "संदेश"],
  "Send": ["Enviar", "Enviar", "Envoyer", "Senden", "भेजें"],
  "Send a file": ["Enviar un archivo", "Enviar um arquivo", "Envoyer un fichier", "Datei senden", "फ़ाइल भेजें"],
  "Join voice": ["Entrar a la voz", "Entrar na voz", "Rejoindre le vocal", "Sprachchat beitreten", "आवाज़ में जुड़ें"],
  "Leave voice": ["Salir de la voz", "Sair da voz", "Quitter le vocal", "Sprachchat verlassen", "आवाज़ से निकलें"],
  "Mute": ["Silenciar", "Silenciar", "Couper le micro", "Stummschalten", "म्यूट करें"],
  "Unmute": ["Activar micro", "Ativar microfone", "Activer le micro", "Stummschaltung aufheben", "अनम्यूट करें"],
  "Push to talk": ["Pulsar para hablar", "Apertar para falar", "Appuyer pour parler", "Zum Sprechen drücken", "दबाकर बोलें"],
  "Shared clipboard": ["Portapapeles compartido", "Área de transferência compartilhada", "Presse-papiers partagé", "Geteilte Zwischenablage", "साझा क्लिपबोर्ड"],
  "Text and pictures you copy go to the others in the stream.": ["El texto y las imágenes que copies llegan a los demás.", "Textos e imagens que você copiar vão para os outros.", "Les textes et images copiés vont aux autres.", "Kopierte Texte und Bilder gehen an die anderen im Stream.", "आप जो टेक्स्ट और तस्वीरें कॉपी करेंगे, वे स्ट्रीम में बाकी लोगों को मिलेंगी।"],
  "Games": ["Juegos", "Jogos", "Jeux", "Spiele", "गेम"],
  "Games on the host": ["Juegos del equipo", "Jogos do host", "Jeux de l’hôte", "Spiele auf dem Host", "होस्ट के गेम"],
  "Game overlay": ["Superposición en el juego", "Sobreposição no jogo", "Superposition en jeu", "Spiel-Overlay", "गेम ओवरले"],
  "Nobody else is here yet.": ["Aún no hay nadie más.", "Ainda não há mais ninguém.", "Personne d’autre pour l’instant.", "Noch ist niemand sonst da.", "अभी और कोई नहीं है।"],
  "Say hi, or drop or paste a file.": ["Saluda, o suelta o pega un archivo.", "Diga oi, ou solte ou cole um arquivo.", "Dites bonjour, ou déposez ou collez un fichier.", "Sag Hallo, oder zieh eine Datei hierher oder füge sie ein.", "हाय कहें, या फ़ाइल यहाँ छोड़ें या पेस्ट करें।"],
  "Drop to offer it to everyone here": ["Suelta para ofrecerlo a todos", "Solte para oferecer a todos aqui", "Déposez pour le proposer à tous", "Loslassen, um es allen hier anzubieten", "छोड़ें, यहाँ सबको मिलेगा"],

  // Friends and account
  "Add a friend": ["Añadir un amigo", "Adicionar um amigo", "Ajouter un ami", "Freund hinzufügen", "दोस्त जोड़ें"],
  "Add": ["Añadir", "Adicionar", "Ajouter", "Hinzufügen", "जोड़ें"],
  "Your friend ID": ["Tu ID de amigo", "Seu ID de amigo", "Votre ID d’ami", "Deine Freundes-ID", "आपकी फ़्रेंड ID"],
  "Copy ID": ["Copiar ID", "Copiar ID", "Copier l’ID", "ID kopieren", "ID कॉपी करें"],
  "Search friends": ["Buscar amigos", "Buscar amigos", "Rechercher des amis", "Freunde suchen", "दोस्त खोजें"],
  "Ask to connect": ["Pedir conexión", "Pedir para conectar", "Demander à se connecter", "Verbindung anfragen", "कनेक्ट करने को कहें"],
  "Unfriend": ["Eliminar amigo", "Desfazer amizade", "Retirer des amis", "Freund entfernen", "दोस्ती हटाएँ"],
  "Welcome to Desklasso": ["Te damos la bienvenida a Desklasso", "Boas-vindas ao Desklasso", "Bienvenue dans Desklasso", "Willkommen bei Desklasso", "Desklasso में स्वागत है"],
  "Email": ["Correo", "E-mail", "E-mail", "E-Mail", "ईमेल"],
  "Password": ["Contraseña", "Senha", "Mot de passe", "Passwort", "पासवर्ड"],
  "Sign in": ["Iniciar sesión", "Entrar", "Se connecter", "Anmelden", "साइन इन करें"],
  "Sign in with Google": ["Iniciar sesión con Google", "Entrar com o Google", "Se connecter avec Google", "Mit Google anmelden", "Google से साइन इन करें"],
  "Create account": ["Crear cuenta", "Criar conta", "Créer un compte", "Konto erstellen", "खाता बनाएँ"],
  "Sign out": ["Cerrar sesión", "Sair", "Se déconnecter", "Abmelden", "साइन आउट करें"],
  "Skip for now": ["Omitir por ahora", "Pular por enquanto", "Passer pour l’instant", "Vorerst überspringen", "अभी छोड़ें"],
  "Forgot password": ["Olvidé la contraseña", "Esqueci a senha", "Mot de passe oublié", "Passwort vergessen", "पासवर्ड भूल गए"],
  "Add photo": ["Añadir foto", "Adicionar foto", "Ajouter une photo", "Foto hinzufügen", "फ़ोटो जोड़ें"],
  "Change photo": ["Cambiar foto", "Trocar foto", "Changer la photo", "Foto ändern", "फ़ोटो बदलें"],
  "Remove photo": ["Quitar foto", "Remover foto", "Retirer la photo", "Foto entfernen", "फ़ोटो हटाएँ"],
  "Your devices": ["Tus dispositivos", "Seus dispositivos", "Vos appareils", "Deine Geräte", "आपके डिवाइस"],
  "This device": ["Este dispositivo", "Este dispositivo", "Cet appareil", "Dieses Gerät", "यह डिवाइस"],

  // Settings
  "Desklasso Settings": ["Ajustes de Desklasso", "Configurações do Desklasso", "Paramètres de Desklasso", "Desklasso-Einstellungen", "Desklasso सेटिंग्स"],
  "General": ["General", "Geral", "Général", "Allgemein", "सामान्य"],
  "Language": ["Idioma", "Idioma", "Langue", "Sprache", "भाषा"],
  "Some texts are still in English.": ["Algunos textos siguen en inglés.", "Alguns textos ainda estão em inglês.", "Certains textes sont encore en anglais.", "Einige Texte sind noch auf Englisch.", "कुछ टेक्स्ट अभी अंग्रेज़ी में हैं।"],
  "Account": ["Cuenta", "Conta", "Compte", "Konto", "खाता"],
  "Streaming": ["Transmisión", "Transmissão", "Diffusion", "Streaming", "स्ट्रीमिंग"],
  "Video": ["Vídeo", "Vídeo", "Vidéo", "Video", "वीडियो"],
  "Viewer": ["Vista", "Visualização", "Affichage", "Anzeige", "देखना"],
  "Audio": ["Audio", "Áudio", "Audio", "Audio", "ऑडियो"],
  "Network": ["Red", "Rede", "Réseau", "Netzwerk", "नेटवर्क"],
  "Packet priority": ["Prioridad de paquetes", "Prioridade de pacotes", "Priorité des paquets", "Paketpriorität", "पैकेट प्राथमिकता"],
  "Quality of Service (High Packet Priority)": ["Calidad de servicio (prioridad alta de paquetes)", "Qualidade de serviço (alta prioridade de pacotes)", "Qualité de service (priorité élevée des paquets)", "Quality of Service (hohe Paketpriorität)", "सेवा की गुणवत्ता (उच्च पैकेट प्राथमिकता)"],
  "Hints to your router and Wi-Fi queue that Desklasso's voice, input, and stream packets are high priority. Some routers or ISPs may drop or throttle marked packets.": ["Indica a tu router y a la cola del Wi-Fi que los paquetes de voz, entrada y transmisión de Desklasso tienen prioridad alta. Algunos routers o proveedores pueden descartar o ralentizar los paquetes marcados.", "Indica ao seu roteador e à fila do Wi-Fi que os pacotes de voz, entrada e transmissão do Desklasso têm alta prioridade. Alguns roteadores ou provedores podem descartar ou limitar pacotes marcados.", "Indique à votre routeur et à la file Wi-Fi que les paquets de voix, de commandes et de diffusion de Desklasso sont prioritaires. Certains routeurs ou fournisseurs peuvent rejeter ou ralentir les paquets marqués.", "Sagt deinem Router und der WLAN-Warteschlange, dass Sprach-, Eingabe- und Streampakete von Desklasso hohe Priorität haben. Manche Router oder Anbieter verwerfen oder drosseln markierte Pakete.", ""],
  "Turn it off by itself if the connection gets worse": ["Desactivarla automáticamente si la conexión empeora", "Desativar automaticamente se a conexão piorar", "La désactiver automatiquement si la connexion se dégrade", "Automatisch ausschalten, wenn die Verbindung schlechter wird", ""],
  "Otherwise Desklasso asks you first.": ["Si no, Desklasso te pregunta antes.", "Caso contrário, o Desklasso pergunta antes.", "Sinon, Desklasso vous demande d’abord.", "Sonst fragt Desklasso dich vorher.", ""],
  "The connection got worse after high packet priority came on. Your router or provider may be dropping marked packets.": ["La conexión empeoró al activarse la prioridad alta de paquetes. Puede que tu router o proveedor descarte los paquetes marcados.", "A conexão piorou depois que a alta prioridade de pacotes foi ativada. Seu roteador ou provedor pode estar descartando pacotes marcados.", "La connexion s’est dégradée après l’activation de la priorité élevée des paquets. Votre routeur ou fournisseur rejette peut-être les paquets marqués.", "Die Verbindung wurde schlechter, nachdem die hohe Paketpriorität anging. Vielleicht verwirft dein Router oder Anbieter markierte Pakete.", ""],
  "The connection got worse with high packet priority on, so Desklasso stopped marking packets.": ["La conexión empeoró con la prioridad alta de paquetes, así que Desklasso dejó de marcar los paquetes.", "A conexão piorou com a alta prioridade de pacotes, então o Desklasso parou de marcar os pacotes.", "La connexion s’est dégradée avec la priorité élevée des paquets, Desklasso a donc cessé de les marquer.", "Mit hoher Paketpriorität wurde die Verbindung schlechter, deshalb markiert Desklasso keine Pakete mehr.", ""],
  "Disable QoS": ["Desactivar QoS", "Desativar QoS", "Désactiver la QoS", "QoS ausschalten", "QoS बंद करें"],
  "Relays": ["Retransmisores", "Retransmissores", "Relais", "Relays", "रिले"],
  "Presets": ["Perfiles", "Predefinições", "Préréglages", "Voreinstellungen", "प्रीसेट"],
  "Performance mode": ["Modo de rendimiento", "Modo de desempenho", "Mode de performances", "Leistungsmodus", "परफ़ॉर्मेंस मोड"],
  "Picture": ["Imagen", "Imagem", "Image", "Bild", "तस्वीर"],
  "Resolution": ["Resolución", "Resolução", "Résolution", "Auflösung", "रिज़ॉल्यूशन"],
  "Frame rate": ["Fotogramas por segundo", "Taxa de quadros", "Images par seconde", "Bildrate", "फ़्रेम रेट"],
  "Bitrate": ["Bitrate", "Bitrate", "Débit", "Bitrate", "बिटरेट"],
  "Bitrate mode": ["Modo de bitrate", "Modo de bitrate", "Mode de débit", "Bitraten-Modus", "बिटरेट मोड"],
  "Balanced": ["Equilibrado", "Equilibrado", "Équilibré", "Ausgewogen", "संतुलित"],
  "Smoother motion": ["Movimiento más fluido", "Movimento mais suave", "Mouvement plus fluide", "Flüssigere Bewegung", "ज़्यादा स्मूद"],
  "Sharper frames": ["Imagen más nítida", "Imagem mais nítida", "Image plus nette", "Schärferes Bild", "ज़्यादा साफ़ तस्वीर"],
  "Preferred codec": ["Códec preferido", "Codec preferido", "Codec préféré", "Bevorzugter Codec", "पसंदीदा कोडेक"],
  "Encode with": ["Codificar con", "Codificar com", "Encoder avec", "Encodieren mit", "इससे एनकोड करें"],
  "Smoothness": ["Fluidez", "Fluidez", "Fluidité", "Flüssigkeit", "स्मूदनेस"],
  "Fast controls": ["Controles rápidos", "Controles rápidos", "Commandes rapides", "Schnelle Steuerung", "तेज़ कंट्रोल"],
  "Smoothest picture": ["Imagen más fluida", "Imagem mais fluida", "Image la plus fluide", "Flüssigstes Bild", "सबसे स्मूद तस्वीर"],
  "Smoothest hides most stutters on weak Wi-Fi and mobile data, but controls react later.": ["La imagen más fluida oculta casi todos los tirones con Wi-Fi débil y datos móviles, pero los controles responden más tarde.", "A imagem mais fluida esconde a maioria dos engasgos em Wi-Fi fraco e dados móveis, mas os controles respondem mais tarde.", "L’image la plus fluide masque la plupart des saccades en Wi-Fi faible et en données mobiles, mais les commandes réagissent plus tard.", "Das flüssigste Bild verdeckt die meisten Ruckler bei schwachem WLAN und mobilen Daten, aber die Steuerung reagiert später.", "सबसे स्मूद तस्वीर कमज़ोर वाई-फ़ाई और मोबाइल डेटा पर ज़्यादातर अटकाव छिपाती है, लेकिन कंट्रोल देर से जवाब देते हैं।"],
  "Viewer sharpening": ["Nitidez en la vista", "Nitidez na visualização", "Netteté à l’affichage", "Schärfen beim Zuschauer", "देखने में शार्पनिंग"],
  "Sharpens the picture on this device. 0% turns it off.": ["Da nitidez a la imagen en este dispositivo. 0 % la desactiva.", "Deixa a imagem mais nítida neste dispositivo. 0% desativa.", "Accentue l’image sur cet appareil. 0 % désactive.", "Schärft das Bild auf diesem Gerät. 0 % schaltet es aus.", "इस डिवाइस पर तस्वीर साफ़ करता है। 0% से बंद होता है।"],
  "Stats overlay": ["Estadísticas en pantalla", "Estatísticas na tela", "Statistiques à l’écran", "Statistik-Anzeige", "आँकड़ों का ओवरले"],
  "Microphone and speaker": ["Micrófono y altavoz", "Microfone e alto-falante", "Micro et haut-parleur", "Mikrofon und Lautsprecher", "माइक और स्पीकर"],
  "System default": ["Predeterminado del sistema", "Padrão do sistema", "Par défaut du système", "Systemstandard", "सिस्टम डिफ़ॉल्ट"],
  "Sound": ["Sonido", "Som", "Son", "Ton", "आवाज़"],
  "Stream computer audio": ["Transmitir el audio del equipo", "Transmitir o áudio do computador", "Diffuser le son de l’ordinateur", "Computerton übertragen", "कंप्यूटर का ऑडियो भेजें"],
  // Voice chat and control
  "Voice chat": ["Chat de voz", "Chat de voz", "Salon vocal", "Sprachchat", "वॉइस चैट"],
  "Start a voice chat": ["Iniciar un chat de voz", "Iniciar um chat de voz", "Démarrer un salon vocal", "Sprachchat starten", "वॉइस चैट शुरू करें"],
  "Voice chat link": ["Enlace del chat de voz", "Link do chat de voz", "Lien du salon vocal", "Link zum Sprachchat", "वॉइस चैट का लिंक"],
  "Invite to my PC": ["Invitar a mi PC", "Convidar para o meu PC", "Inviter sur mon PC", "Zu meinem PC einladen", "मेरे PC पर बुलाएँ"],
  "Call sounds": ["Sonidos de llamada", "Sons de chamada", "Sons d’appel", "Anruftöne", "कॉल की आवाज़ें"],
  "Share screen": ["Compartir pantalla", "Compartilhar tela", "Partager l’écran", "Bildschirm teilen", "स्क्रीन दिखाएँ"],
  "Start talking": ["Empezar a hablar", "Começar a falar", "Commencer à parler", "Jetzt sprechen", "बात शुरू करें"],
  "Join with a link": ["Entrar con un enlace", "Entrar com um link", "Rejoindre avec un lien", "Mit einem Link beitreten", "लिंक से जुड़ें"],
  "Invite someone": ["Invitar a alguien", "Convidar alguém", "Inviter quelqu’un", "Jemanden einladen", "किसी को बुलाएँ"],
  "Voice connected": ["Voz conectada", "Voz conectada", "Vocal connecté", "Sprachchat verbunden", "वॉइस जुड़ गया"],
  "Voice quality": ["Calidad de voz", "Qualidade da voz", "Qualité vocale", "Sprachqualität", "आवाज़ की क्वालिटी"],
  "When others hear you": ["Cuándo te oyen", "Quando os outros ouvem você", "Quand on vous entend", "Wann andere dich hören", "दूसरे आपको कब सुनें"],
  "Clean up my microphone": ["Limpiar mi micrófono", "Limpar meu microfone", "Nettoyer mon micro", "Mein Mikrofon bereinigen", "मेरा माइक साफ़ करें"],
  "What you hear": ["Lo que oyes", "O que você ouve", "Ce que vous entendez", "Was du hörst", "आप क्या सुनते हैं"],
  "Stop sharing": ["Dejar de compartir", "Parar de compartilhar", "Arrêter le partage", "Teilen beenden", "दिखाना बंद करें"],
  "Watch": ["Ver", "Assistir", "Regarder", "Zuschauen", "देखें"],
  "Friends in voice": ["Amigos en voz", "Amigos na voz", "Amis en vocal", "Freunde im Sprachchat", "वॉइस में दोस्त"],
  "Call a friend": ["Llamar a un amigo", "Chamar um amigo", "Appeler un ami", "Einen Freund anrufen", "दोस्त को बुलाएँ"],
  "Call": ["Llamar", "Chamar", "Appeler", "Anrufen", "बुलाएँ"],
  "Voice settings": ["Ajustes de voz", "Configurações de voz", "Réglages vocaux", "Spracheinstellungen", "आवाज़ की सेटिंग्स"],
  "Remove background noise": ["Quitar el ruido de fondo", "Remover ruído de fundo", "Supprimer le bruit de fond", "Hintergrundgeräusche entfernen", "पीछे का शोर हटाएँ"],
  "Remove echo": ["Quitar el eco", "Remover eco", "Supprimer l’écho", "Echo entfernen", "गूँज हटाएँ"],
  "Even out my volume": ["Igualar mi volumen", "Equilibrar meu volume", "Équilibrer mon volume", "Meine Lautstärke ausgleichen", "मेरी आवाज़ एक जैसी रखें"],
  "Lower the stream while someone talks": ["Bajar la transmisión cuando alguien habla", "Baixar a transmissão quando alguém fala", "Baisser le flux quand quelqu’un parle", "Stream leiser, wenn jemand spricht", "किसी के बोलने पर स्ट्रीम धीमी करें"],
  "View only": ["Solo ver", "Só assistir", "Lecture seule", "Nur zusehen", "सिर्फ़ देखना"],
  "Control enabled": ["Control activado", "Controle ativado", "Contrôle activé", "Steuerung aktiv", "नियंत्रण चालू"],
  "Request control": ["Pedir el control", "Pedir controle", "Demander le contrôle", "Steuerung anfragen", "नियंत्रण माँगें"],
  "Give control": ["Dar el control", "Dar controle", "Donner le contrôle", "Steuerung geben", "नियंत्रण दें"],
  "Take back": ["Recuperar", "Retomar", "Reprendre", "Zurücknehmen", "वापस लें"],
  "New guests watch first": ["Los invitados primero solo ven", "Novos convidados só assistem", "Les invités regardent d’abord", "Neue Gäste sehen erst zu", "नए मेहमान पहले सिर्फ़ देखें"],
  "Noise suppression": ["Supresión de ruido", "Supressão de ruído", "Suppression du bruit", "Rauschunterdrückung", "शोर कम करें"],
  "Exclude Discord audio": ["Excluir el audio de Discord", "Excluir o áudio do Discord", "Exclure le son de Discord", "Discord-Ton ausschließen", "Discord का ऑडियो छोड़ें"],
  "Other apps to leave out": ["Otras apps que excluir", "Outros apps para excluir", "Autres applis à exclure", "Weitere Apps ausschließen", "और ऐप छोड़ें"],
  "Game audio only": ["Solo audio del juego", "Só áudio do jogo", "Son du jeu seulement", "Nur Spielton", "सिर्फ़ गेम का ऑडियो"],
  "Touch controls": ["Controles táctiles", "Controles de toque", "Commandes tactiles", "Touch-Steuerung", "टच कंट्रोल"],
  "Edit layout": ["Editar diseño", "Editar layout", "Modifier la disposition", "Layout bearbeiten", "लेआउट बदलें"],
  "Vibration": ["Vibración", "Vibração", "Vibration", "Vibration", "वाइब्रेशन"],
  "Startup": ["Inicio", "Inicialização", "Démarrage", "Start", "स्टार्टअप"],
  "Start minimized to tray on boot": ["Iniciar minimizado con el sistema", "Iniciar minimizado com o sistema", "Démarrer réduit avec le système", "Beim Systemstart minimiert starten", "कंप्यूटर चालू होते ही ट्रे में शुरू करें"],
  "Run as administrator": ["Ejecutar como administrador", "Executar como administrador", "Exécuter en administrateur", "Als Administrator ausführen", "एडमिनिस्ट्रेटर के रूप में चलाएँ"],
  "Reset all settings": ["Restablecer todos los ajustes", "Redefinir todas as configurações", "Réinitialiser tous les paramètres", "Alle Einstellungen zurücksetzen", "सभी सेटिंग्स रीसेट करें"],
};

/** The text in `language`, keeping the spaces around it. */
export function translate(text: string, language: Language): string {
  const row = language !== "en" && has(TEXTS, text.trim()) ? TEXTS[text.trim()] : null;
  const translated = row?.[ORDER.indexOf(language as (typeof ORDER)[number])];
  return translated ? text.replace(text.trim(), () => translated) : text;
}

const STORAGE_KEY = "vmax.language";
const isLanguage = (value: unknown): value is Language => typeof value === "string" && has(LANGUAGES, value);

/** The language picked in Settings, or "" to follow the system. */
export function savedLanguage(): Language | "" {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    return isLanguage(saved) ? saved : "";
  } catch { return ""; }
}

export function pickLanguage(saved: Language | "", system: readonly string[]): Language {
  if (saved) return saved;
  // The first language the system knows wins, also when it is one Desklasso lacks.
  const first = system[0]?.slice(0, 2).toLowerCase();
  return isLanguage(first) ? first : "en";
}

const ATTRIBUTES = ["title", "aria-label", "placeholder"];
const SKIP = "[translate=no], script, style, textarea";
/** What React wrote, and what was shown instead. */
const texts = new WeakMap<Node, { from: string; shown: string }>();
let language: Language = "en";
let observer: MutationObserver | null = null;

function swap(node: Node, value: string, write: (text: string) => void) {
  const known = texts.get(node);
  const from = known && known.shown === value ? known.from : value;
  const shown = translate(from, language);
  if (shown === from) texts.delete(node); else texts.set(node, { from, shown });
  if (shown !== value) write(shown);
}

function swapText(node: Text) {
  if (!node.parentElement?.closest(SKIP)) swap(node, node.data, (text) => { node.data = text; });
}

function swapAttributes(element: Element) {
  if (element.closest("[translate=no]")) return;
  for (const name of ATTRIBUTES) {
    const attribute = element.getAttributeNode(name);
    if (attribute) swap(attribute, attribute.value, (text) => { attribute.value = text; });
  }
}

function swapTree(root: Node) {
  if (root instanceof Text) return swapText(root);
  if (!(root instanceof Element)) return;
  swapAttributes(root);
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node instanceof Text) swapText(node); else swapAttributes(node as Element);
  }
}

function show(next: Language) {
  language = next;
  document.documentElement.lang = next;
  swapTree(document.body);
  if (next === "en") {
    observer?.disconnect();
    observer = null;
  } else if (!observer) {
    observer = new MutationObserver((changes) => {
      for (const change of changes) {
        if (change.type === "childList") change.addedNodes.forEach(swapTree);
        else if (change.type === "attributes") swapAttributes(change.target as Element);
        else swapText(change.target as Text);
      }
    });
    observer.observe(document.body, { subtree: true, childList: true, characterData: true, attributeFilter: ATTRIBUTES });
  }
}

export function setLanguage(next: Language | "") {
  try { localStorage.setItem(STORAGE_KEY, next); } catch { /* This window still changes. */ }
  show(pickLanguage(next, navigator.languages));
}

/** Call once per window. The other windows follow a change made in one. */
export function startLanguage() {
  const apply = () => show(pickLanguage(savedLanguage(), navigator.languages));
  window.addEventListener("storage", (event) => { if (event.key === STORAGE_KEY) apply(); });
  apply();
}
