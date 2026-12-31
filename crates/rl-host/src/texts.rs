//! The owner's texts (review of 2026-12-25, `batches/P6-57.md`), put in the game's files when these are read:
//! research messages, names and menu lines, by their keys. The install is never touched.

/// Values of `[TEXTE]` in `EVENTS.INI`: the message's number, its text; the first `*` starts the second line.
pub(crate) const MESSAGES: &[(&str, &str)] = &[
    ("002", "Nossos FAZENDEIROS fizeram foices! *Agora eles colhem mais rapidamente."),
    ("003", "Nossos FAZENDEIROS criaram ferramentas ainda melhores! *Estão colhendo em velocidade máxima."),
    ("004", "Inventamos o CIRCO! *Agora podemos treinar o DELL'ORSO."),
    ("005", "Melhoramos a nossa sopa! *Cada COLONO agora custa 4 de COMIDA em vez de 5."),
    ("006", "Melhoramos as técnicas do CIRCO! *Agora podemos treinar o RHINO."),
    ("008", "Nossos FAZENDEIROS têm novas sacas! *Eles carregam 2 de COMIDA por viagem."),
    ("009", "Os DELL'ORSOS foram amansados! *Cada um custa 7 de COMIDA e 1 ROCHA (antes: 10 e 2)."),
    ("010", "Os RHINOS estão mais dóceis! *Cada um custa 10 de COMIDA e 3 ROCHAS (antes: 15 e 5)."),
    ("011", "A nova sela cansa menos os DELL'ORSOS: *eles precisam comer com bem menos frequência."),
    ("012", "A armadura mais leve cansa menos os RHINOS: *eles precisam comer com bem menos frequência."),
    ("013", "Pusemos amido na COMIDA! *Todas as UNIDADES precisam comer com menos frequência."),
    ("014", "Nossa fama na agricultura atrai gente! *Cada COLONO agora custa só 3 de COMIDA."),
    ("015", "Nossos DELL'ORSOS estão menos gulosos! *Eles aguentam ainda mais tempo sem comer."),
    ("016", "Nossos RHINOS estão menos gulosos! *Eles aguentam ainda mais tempo sem comer."),
    ("017", "Graças a uma nova receita de sopa, *todas as UNIDADES aguentam ainda mais tempo sem comer!"),
    ("018", "Espantoso! Nossos vegetais têm raízes comestíveis! *Cada vegetal colhido agora enche 2 sacos de COMIDA."),
    ("102", "Nosso poder de luta aumentou: *+1 de dano em cada golpe!"),
    ("104", "Inventamos a CATAPULTA! *Esta torre vai reforçar nossas defesas."),
    ("105", "O treinamento intensivo deu resultado! *+1 de alcance para as UNIDADES que atiram e para as torres."),
    ("106", "Agora podemos treinar o ARQUEIRO: *ele atira de longe e também rouba tecnologia!"),
    ("107", "A prática leva à perfeição! *Nossas UNIDADES atacam mais rápido do que nunca."),
    ("108", "Nossos prédios foram reforçados! *Agora eles têm 50% mais pontos de vida!"),
    ("109", "Inventamos o SPEEDER e a OFICINA que o constrói! *(com a ajuda dos nossos MECÂNICOS, claro!)"),
    ("110", "A pesquisa sobre blindagem teve sucesso! *Nossos VEÍCULOS sofrem 1 de dano a menos em cada golpe."),
    ("111", "Nossos soldados ganharam experiência: *agora podemos treinar o CAPITÃO!"),
    ("112", "Inventamos o CANHÃO! *Esta torre vai fortalecer nossa defesa."),
    ("113", "Inventamos o BOMBARDEIRO! *Agora podemos jogar explosivos nos inimigos."),
    (
        "115",
        "Estamos atirando mais longe do que nunca! *Mais +1 de alcance para as UNIDADES que atiram e para as torres.",
    ),
    ("116", "Nossos MECÂNICOS inventaram o BUNKER! *(puseram um motor num CANHÃO!)"),
    ("117", "Nossos prédios estão o mais forte que podem ficar! *Agora eles têm o dobro dos pontos de vida do início."),
    ("118", "Nossas UNIDADES estão atacando *em velocidade máxima!"),
    ("119", "A blindagem dos nossos VEÍCULOS chegou ao máximo! *Eles sofrem 2 de dano a menos em cada golpe."),
    ("207", "O MURO irá melhorar nossas defesas! *(só não pode pichar!)"),
    ("208", "Nosso CONSTRUTOR está mais rápido! *Agora ele constrói prédios 1,5 vez mais rápido."),
    ("209", "Inventamos o HELIPORTO, o HELICÓPTERO e o BALÃO! *Vamos tomar os céus!"),
    ("210", "Nossos armazéns foram ampliados! *Cada um agora guarda 150 em vez de 100."),
    ("211", "Ferramentas mais leves! *O CONSTRUTOR agora carrega 2 ROCHAS por viagem."),
    ("212", "Com novas ferramentas, *o CONSTRUTOR escava ROCHAS mais rápido."),
    ("213", "Inventamos o FAROL! *Ele dá uma visão muito maior das áreas ao redor."),
    ("214", "Inventamos o HOSPITAL! *Ele cura os feridos em troca de COMIDA (animais não, é claro!)."),
    ("215", "Inventamos a GARAGEM! *Ela conserta VEÍCULOS por completo, melhor que o MECÂNICO."),
    (
        "217",
        "Nosso CONSTRUTOR tem ferramentas aperfeiçoadas! *Agora ele constrói 2 vezes mais rápido do que no início.",
    ),
    (
        "218",
        "Nosso CONSTRUTOR agora escava calcário e também granito! *Ele tira ROCHAS 2 vezes mais rápido do que no início.",
    ),
    ("219", "Melhoramos nossos VEÍCULOS! *BUNKER, CEIFEIRO e SUN têm 1 lugar a mais."),
    ("220", "Nossos armazéns chegaram ao tamanho máximo! *Cada um agora guarda 200 em vez de 150."),
    ("222", "Inventamos a BARRACA DE CAMPANHA! *As UNIDADES lá dentro não sentem fome."),
    ("223", "Nossos VEÍCULOS chegaram ao limite! *BUNKER, CEIFEIRO e SUN têm 2 lugares a mais."),
    ("304", "Descobrimos a magia da VISÃO! *Ela revela uma área distante do mapa."),
    ("305", "Nossos DRUIDAS estão mais fortes! *+2 de dano em cada golpe, e também na magia NOVA."),
    ("306", "Descobrimos a magia da PETRIFICAÇÃO! *Ela paralisa uma unidade inimiga."),
    ("307", "Nossos DRUIDAS desenvolveram um escudo psíquico! *Nossas UNIDADES sofrem 25% menos dano da magia NOVA."),
    ("309", "Descobrimos a magia do ESPELHO! *Ela cria uma cópia temporária de uma unidade."),
    ("310", "Descobrimos a magia da ARMADURA! *Ela protege uma unidade por algum tempo."),
    ("311", "A reserva de MANA dos nossos DRUIDAS aumentou: *de 10 para 15!"),
    ("312", "O escudo psíquico alcançou seu poder máximo! *Nossas UNIDADES sofrem 50% menos dano da magia NOVA."),
    ("313", "Descobrimos a magia NOVA! *Um ataque poderoso contra unidades e prédios."),
    ("314", "A reserva de MANA dos nossos DRUIDAS *chegou ao máximo: 20!"),
    ("315", "Agora podemos transformar um MONASTÉRIO *em um MONASTÉRIO DE FUSÃO!"),
    ("316", "Nossos DRUIDAS estão no auge de seu poder! *A magia NOVA agora causa +20 de dano."),
    ("317", "Nossos DRUIDAS recuperam MANA *duas vezes mais rápido perto do CRISTAL!"),
    ("404", "O CLÃ AMARELO não é mais nosso aliado!!!"),
    ("405", "O CLÃ VERDE não é mais nosso aliado!!!"),
    ("411", "O CLÃ VERDE foi eliminado!"),
    // Not in the game's file: the player's defeat in a skirmish (P6-48).
    ("412", "NOSSO CLÃ foi eliminado!"),
    ("501", "Nosso ARQUEIRO roubou uma tecnologia!"),
    ("502", "O ARQUEIRO não conseguiu roubar nada!"),
    // Not in the game's file: why a barter between two players has ended (P6-79).
    ("607", "O tempo da troca esgotou !!!"),
    ("608", "Seu oponente recusou a troca !!!"),
];

/// `NAME` in `RISING.INI`, by section.
pub(crate) const NAMES: &[(&str, &str)] = &[
    ("PRETRE", "DRUIDA"),
    ("ARAIGNEE", "ARANHA"),
    ("FOURMI", "FORMIGA"),
    ("TORTUE", "TARTARUGA"),
    ("HERSE", "PONTE ELEVADIÇA"),
];

/// Lines of `TEXTES.TXT`, by the number the game gives them: sections, comments and empty lines do not count.
pub(crate) const LINES: &[(usize, &str)] =
    &[(117, "CONEXÃO"), (118, "Criar uma sessão"), (60, "Arqueiro"), (69, "Aranha")];

/// `text` in the game's code page. All letters used here are the same in Latin-1.
fn bytes(text: &str) -> Vec<u8> {
    text.chars().map(|c| u8::try_from(c).expect("a Latin-1 letter")).collect()
}

/// The file `name` (lower case) with the owner's texts, if it has a place for one of them.
pub(crate) fn apply(name: &str, data: &[u8]) -> Option<Vec<u8>> {
    let mut lines: Vec<Vec<u8>> = data.split(|b| *b == b'\n').map(<[u8]>::to_vec).collect();
    let changed = match name {
        "events.ini" => MESSAGES.iter().filter(|(key, text)| set_value(&mut lines, "TEXTE", key, text)).count(),
        "rising.ini" => NAMES.iter().filter(|(section, text)| set_value(&mut lines, section, "NAME", text)).count(),
        "textes.txt" => set_lines(&mut lines),
        _ => 0,
    };
    (changed > 0).then(|| lines.join(&b'\n'))
}

/// Sets `key` of `section`; a key that is missing goes to the head of the section.
fn set_value(lines: &mut Vec<Vec<u8>>, section: &str, key: &str, text: &str) -> bool {
    let head = format!("[{section}]");
    let Some(start) = lines.iter().position(|l| l.trim_ascii().eq_ignore_ascii_case(head.as_bytes())) else {
        return false;
    };
    let end = lines[start + 1..].iter().position(|l| l.starts_with(b"[")).map_or(lines.len(), |n| start + 1 + n);
    let is_key = |l: &Vec<u8>| {
        let at = l.iter().position(|b| *b == b'=');
        at.is_some_and(|at| l[..at].trim_ascii().eq_ignore_ascii_case(key.as_bytes()))
    };
    let line = [key.as_bytes(), b"=", &bytes(text), b"\r"].concat();
    match (start + 1..end).find(|&i| is_key(&lines[i])) {
        Some(i) => lines[i] = line,
        None => lines.insert(start + 1, line),
    }
    true
}

fn set_lines(lines: &mut [Vec<u8>]) -> usize {
    let counts = |l: &&mut Vec<u8>| {
        let l = l.trim_ascii();
        !l.is_empty() && l != b"\x1a" && !l.starts_with(b"[") && !l.starts_with(b"//")
    };
    let mut changed = 0;
    for (n, line) in lines.iter_mut().filter(counts).enumerate() {
        if let Some((_, text)) = LINES.iter().find(|(at, _)| *at == n) {
            *line = [&bytes(text)[..], b"\r"].concat();
            changed += 1;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_go_to_their_section_and_missing_ones_are_added() {
        let was = b"[EVENEMENT]\r\n102 = LABO\r\n[TEXTE]\r\n101 = a\r\n102 = b\r\n303 = c\r\n";
        let is = String::from_utf8_lossy(&apply("events.ini", was).unwrap()).into_owned();
        assert!(is.starts_with("[EVENEMENT]\r\n102 = LABO\r\n[TEXTE]\r\n"), "{is}");
        assert!(is.contains("\r\n102=Nosso poder de luta aumentou: *+1 de dano em cada golpe!\r\n"));
        assert!(!is.contains("102 = b") && is.contains("101 = a\r\n"));
        assert_eq!(is.matches("\n223=").count(), 1);
        assert_eq!(apply("events.ini", b"103 = no section"), None);
    }

    #[test]
    fn names_and_lines_are_set_in_place() {
        let was = b"[TORTUE]\r\nRAYON=10\r\nNAME=x\r\n\r\n[CIRQUE]\r\nNAME=CIRCO\r\n";
        let want = b"[TORTUE]\r\nRAYON=10\r\nNAME=TARTARUGA\r\n\r\n[CIRQUE]\r\nNAME=CIRCO\r\n";
        assert_eq!(apply("rising.ini", was).unwrap(), want);
        let was: String = (0..70).map(|i| format!("// c{i}\r\n\r\nline {i}\r\n")).collect();
        let is = apply("textes.txt", format!("[FRANCAIS]\r\n{was}").as_bytes()).unwrap();
        let is = String::from_utf8(is).unwrap();
        assert!(is.contains("// c60\r\n\r\nArqueiro\r\n") && is.contains("// c69\r\n\r\nAranha\r\n"));
        assert!(is.contains("line 59\r\n") && is.contains("line 61\r\n") && !is.contains("line 60"));
        assert_eq!(apply("monde01.txt", b"x"), None);
    }

    /// The message bar has two lines of about 75 letters.
    #[test]
    fn texts_fit() {
        for (key, text) in MESSAGES {
            assert!(text.split('*').count() <= 2, "{key}");
            assert!(text.split('*').all(|l| l.trim().chars().count() <= 75), "{key}");
        }
        let all = MESSAGES.iter().chain(NAMES).map(|t| t.1).chain(LINES.iter().map(|t| t.1));
        all.for_each(|t| assert!(!bytes(t).contains(&b'\n')));
    }
}
