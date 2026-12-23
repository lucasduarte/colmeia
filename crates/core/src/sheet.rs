//! Planilhas: dados de entrada dos roteiros e resultados.

use crate::{lang::{self, Lang}, vars, ensure, t};
use anyhow::{Context, Result};
use calamine::{Data, Reader};
use chrono::SubsecRound;
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_BYTES: u64 = 50 << 20;
/// Limite de caracteres por célula no Excel.
const MAX_CELL: usize = 32_767;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sheet {
    pub columns: Vec<String>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// Número da linha como aparece no Excel ou no editor de texto.
    pub number: usize,
    pub cells: Vec<String>,
}

/// `.xlsx`, `.xls`, `.ods` e `.csv` têm os nomes das colunas na primeira linha. Em `.txt`, cada
/// linha é um valor da coluna `texto`, ou `text` nas outras línguas.
pub fn read(path: &Path) -> Result<Sheet> {
    let size = fs::metadata(path).with_context(|| t!("a planilha não foi encontrada: {}", path.display()))?.len();
    ensure!(size <= MAX_BYTES, "a planilha passa de 50 MB");
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let table = match ext.as_str() {
        "txt" => {
            let text = decode(&fs::read(path)?, lang::current());
            let rows = text.lines().enumerate().map(|(i, l)| Row { number: i + 1, cells: vec![l.trim().to_string()] });
            let sheet = Sheet { columns: vec![vars::local("texto", lang::current()).into()], rows: rows.filter(|r| !r.cells[0].is_empty()).collect() };
            ensure!(!sheet.rows.is_empty(), "o arquivo está vazio");
            return Ok(sheet);
        }
        "csv" | "tsv" => read_csv(&decode(&fs::read(path)?, lang::current()))?,
        _ => {
            let mut book = calamine::open_workbook_auto(path).context(t!("não foi possível abrir a planilha; use .xlsx, .xls, .ods, .csv ou .txt"))?;
            let range = book.worksheet_range_at(0).context(t!("a planilha não tem abas"))??;
            let first = range.start().map_or(0, |(r, _)| r as usize);
            range.rows().enumerate().map(|(i, r)| Row { number: first + i + 1, cells: r.iter().map(cell_text).collect() }).collect()
        }
    };
    with_header(table)
}

fn with_header(mut table: Vec<Row>) -> Result<Sheet> {
    table.retain(|r| r.cells.iter().any(|c| !c.trim().is_empty()));
    ensure!(!table.is_empty(), "a planilha está vazia");
    let header = table.remove(0);
    let wide = table.iter().find(|r| r.cells.iter().skip(header.cells.len()).any(|c| !c.trim().is_empty()));
    ensure!(wide.is_none(), "a linha {} tem mais colunas do que os títulos; confira se falta uma aspa ou se sobra um separador", wide.map_or(0, |r| r.number));
    // Coluna sem nome não tem como ser usada; sai junto com as células dela.
    let keep: Vec<usize> = (0..header.cells.len()).filter(|i| !header.cells[*i].trim().is_empty()).collect();
    let columns: Vec<String> = keep.iter().map(|i| header.cells[*i].trim().to_string()).collect();
    let mut seen = HashSet::new();
    for c in &columns {
        ensure!(seen.insert(vars::key(c)), "a coluna “{c}” aparece duas vezes na planilha");
    }
    ensure!(!table.is_empty(), "a planilha só tem a linha dos títulos");
    let rows = table.into_iter().map(|r| Row { number: r.number, cells: keep.iter().map(|i| r.cells.get(*i).map(|c| c.trim().to_string()).unwrap_or_default()).collect() });
    Ok(Sheet { columns, rows: rows.collect() })
}

pub fn read_text(path: &Path) -> Result<String> {
    Ok(decode(&fs::read(path)?, lang::current()))
}

/// O Excel salva CSV na página de código do Windows, que muda com a língua: em português, Windows-1252, e com ponto e vírgula.
fn decode(bytes: &[u8], lang: Lang) -> String {
    let old = match lang {
        Lang::Ru => encoding_rs::WINDOWS_1251,
        Lang::Zh => encoding_rs::GBK,
        _ => encoding_rs::WINDOWS_1252,
    };
    match encoding_rs::Encoding::for_bom(bytes) {
        Some((enc, _)) => enc.decode(bytes).0.into_owned(),
        None => std::str::from_utf8(bytes).map(String::from).unwrap_or_else(|_| old.decode(bytes).0.into_owned()),
    }
}

fn read_csv(text: &str) -> Result<Vec<Row>> {
    let text = &text.replace("\r\n", "\n");
    // Separadores entre aspas fazem parte do título.
    let first: String = text.lines().next().unwrap_or("").split('"').step_by(2).collect();
    let count = |d: &u8| first.bytes().filter(|b| b == d).count();
    // Sem nenhum, é uma coluna só, e as vírgulas das linhas são texto.
    let delimiter = [b';', b'\t', b','].into_iter().filter(|d| count(d) > 0).max_by_key(|d| (count(d), *d == b',')).unwrap_or(0);
    let mut reader = csv::ReaderBuilder::new().has_headers(false).flexible(true).delimiter(delimiter).from_reader(text.as_bytes());
    reader
        .records()
        .map(|r| {
            let r = r.context(t!("CSV com erro"))?;
            // A posição é a do fim do registro anterior; as linhas em branco no meio também contam.
            let number = r.position().map_or(0, |p| p.line() as usize + text.as_bytes()[p.byte() as usize..].iter().take_while(|b| **b == b'\n').count());
            Ok(Row { number, cells: r.iter().map(String::from).collect() })
        })
        .collect()
}

fn cell_text(d: &Data) -> String {
    match d {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        // O LibreOffice grava "2026-12-25T14:30:00" e "PT14H30M00S".
        Data::DateTimeIso(s) => match s.parse().or_else(|_| s.parse().map(|d: chrono::NaiveDate| d.into())) {
            Ok(t) => moment(t, lang::date_format()),
            Err(_) => s.clone(),
        },
        Data::DurationIso(s) => iso_duration(s).map_or_else(|| s.clone(), clock),
        // Telefones e códigos digitados como número não podem virar "1.1987654321e10" nem "123.0".
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{f:.0}"),
        // O Excel mostra 15 dígitos: 0,1 + 0,2 é 0,3, e não 0,30000000000000004.
        Data::Float(f) => format!("{f:.14e}").parse().unwrap_or(*f).to_string(),
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => if *b { t!("sim") } else { t!("não") },
        // Só a hora: o Excel a guarda como uma fração do primeiro dia de 1900.
        Data::DateTime(t) if t.is_duration() || (0.0..1.0).contains(&t.as_f64()) => clock((t.as_f64() * 86_400.0).round() as i64),
        Data::DateTime(t) => t.as_datetime().map_or_else(|| t.to_string(), |t| moment(t, lang::date_format())),
        other => other.to_string(),
    }
}

fn moment(t: chrono::NaiveDateTime, day: &str) -> String {
    let t = t.round_subsecs(0);
    let date = t.format(day).to_string();
    if t.time() == chrono::NaiveTime::MIN { date } else { format!("{date} {}", t.format("%H:%M")) }
}

fn clock(seconds: i64) -> String {
    let (sign, s) = (if seconds < 0 { "-" } else { "" }, seconds.abs());
    let short = format!("{sign}{:02}:{:02}", s / 3600, s / 60 % 60);
    if s % 60 == 0 { short } else { format!("{short}:{:02}", s % 60) }
}

fn iso_duration(text: &str) -> Option<i64> {
    let (mut total, mut digits) = (0.0, String::new());
    for c in text.strip_prefix("PT")?.chars() {
        if c.is_ascii_digit() || c == '.' {
            digits.push(c);
            continue;
        }
        total += std::mem::take(&mut digits).parse::<f64>().ok()? * match c { 'H' => 3600.0, 'M' => 60.0, 'S' => 1.0, _ => return None };
    }
    Some(total.round() as i64)
}

/// Tabelas gravadas durante uma execução, uma por nome de arquivo.
pub struct Output {
    dir: PathBuf,
    /// O Windows não diferencia maiúsculas: "Recife" e "recife" são o mesmo arquivo.
    tables: Mutex<BTreeMap<String, Table>>,
}

struct Table {
    name: String,
    columns: Vec<String>,
    rows: Vec<Vec<(usize, String)>>,
    /// Cópia linha a linha: se o app cair, o que já foi coletado continua no disco.
    live: File,
}

impl Output {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, tables: Default::default() }
    }

    fn partial(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.parcial.jsonl"))
    }

    pub fn add(&self, name: &str, cells: Vec<(String, String)>) -> Result<()> {
        let name = file_name(name);
        let mut tables = self.tables.lock().unwrap();
        let key = name.to_lowercase();
        if !tables.contains_key(&key) {
            fs::create_dir_all(&self.dir)?;
            let live = File::create(self.partial(&name))?;
            tables.insert(key.clone(), Table { name, columns: vec![], rows: vec![], live });
        }
        let t = tables.get_mut(&key).unwrap();
        writeln!(t.live, "{}", serde_json::to_string(&cells)?)?;
        let row = cells
            .into_iter()
            .map(|(column, value)| {
                let at = t.columns.iter().position(|c| *c == column).unwrap_or_else(|| {
                    t.columns.push(column);
                    t.columns.len() - 1
                });
                (at, value)
            })
            .collect();
        t.rows.push(row);
        Ok(())
    }

    /// Grava os `.xlsx` e apaga as cópias parciais. Se uma falhar, a parcial dela fica; se algum texto não couber na célula, ela vira
    /// a cópia completa. Devolve o que não deu para fazer; a tela escreve "Falha ao" antes.
    pub fn finish(&self) -> Vec<String> {
        let tables = std::mem::take(&mut *self.tables.lock().unwrap());
        let mut problems = vec![];
        for mut t in tables.into_values() {
            let name = std::mem::take(&mut t.name);
            let partial = self.partial(&name);
            let saved = write_xlsx(&self.dir.join(format!("{name}.xlsx")), &t);
            drop(t);
            match saved {
                Ok(0) => drop(fs::remove_file(partial)),
                Ok(cut) => {
                    let whole = self.dir.join(format!("{name}.completo.jsonl"));
                    let kept = if fs::rename(&partial, &whole).is_ok() { whole } else { partial };
                    problems.push(t!("pôr em {name}.xlsx textos com mais de 32.767 caracteres, o limite de uma célula. Textos cortados na planilha: {cut}. Tudo está inteiro em {}", kept.display()));
                }
                Err(e) => problems.push(crate::lang::chain(&e.context(t!("gravar {name}.xlsx; os dados estão em {}", partial.display())))),
            }
        }
        problems
    }
}

/// Devolve quantos textos não couberam na célula e foram cortados.
fn write_xlsx(path: &Path, t: &Table) -> Result<usize> {
    let mut book = rust_xlsxwriter::Workbook::new();
    let sheet = book.add_worksheet();
    let bold = rust_xlsxwriter::Format::new().set_bold();
    sheet.set_freeze_panes(1, 0)?;
    for (i, c) in t.columns.iter().enumerate() {
        let col = u16::try_from(i)?;
        sheet.write_string_with_format(0, col, c, &bold)?;
        let widest = t.rows.iter().take(200).flatten().filter(|(at, _)| *at == i).map(|(_, v)| v.chars().count()).max().unwrap_or(0);
        sheet.set_column_width(col, widest.max(c.chars().count()).clamp(8, 60) as f64 + 2.0)?;
    }
    let mut cut = 0;
    for (r, row) in t.rows.iter().enumerate() {
        for (c, v) in row {
            cut += usize::from(v.chars().count() > MAX_CELL);
            let (r, c) = (u32::try_from(r + 1)?, u16::try_from(*c)?);
            match plain_number(v, vars::point()) {
                Some(n) => sheet.write_number(r, c, n)?,
                // Escrito como texto, um "=…" vindo de um site não vira fórmula.
                None => sheet.write_string(r, c, v.chars().take(MAX_CELL).collect::<String>())?,
            };
        }
    }
    book.save(path)?;
    Ok(cut)
}

/// Só o que volta igual: "00123", "10.50" e códigos longos continuam texto. "1.299" também, porque
/// numa loja brasileira é mil duzentos e noventa e nove. Já em inglês, com `point`, é um número.
fn plain_number(v: &str, point: bool) -> Option<f64> {
    let digits = v.strip_prefix('-').unwrap_or(v);
    let n: f64 = v.parse().ok()?;
    (digits.len() <= 15 && !vars::thousands(v, point) && digits.starts_with(|c: char| c.is_ascii_digit()) && n.to_string() == v).then_some(n)
}

/// Nome de arquivo aceito pelo Windows.
pub fn file_name(name: &str) -> String {
    let clean: String = name.trim().trim_end_matches(".xlsx").chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).take(80).collect();
    if clean.trim().is_empty() { t!("resultado") } else { clean.trim().into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let t = Self(std::env::temp_dir().join(format!("colmeia-{}", crate::model::new_id())));
            fs::create_dir_all(&t.0).unwrap();
            t
        }
        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            fs::write(self.0.join(name), bytes).unwrap();
            self.0.join(name)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn cells(s: &Sheet) -> Vec<Vec<&str>> {
        s.rows.iter().map(|r| r.cells.iter().map(String::as_str).collect()).collect()
    }

    #[test]
    fn csv_do_excel_em_portugues() {
        let t = Temp::new();
        // Windows-1252, ponto e vírgula, aspas, linha em branco, linha curta e coluna sem nome.
        let f = t.file("a.csv", b"E-mail;Descri\xe7\xe3o;;Senha\r\na@x.com;\"um; dois\";lixo;1\r\n;;;\r\n\r\nb@x.com\r\n");
        let s = read(&f).unwrap();
        assert_eq!(s.columns, ["E-mail", "Descrição", "Senha"]);
        assert_eq!(cells(&s), [vec!["a@x.com", "um; dois", "1"], vec!["b@x.com", "", ""]]);
        assert_eq!(s.rows.iter().map(|r| r.number).collect::<Vec<_>>(), [2, 5]);
        let s = read(&t.file("b.csv", "\u{feff}nome,preço\nA,\"1,5\"\n".as_bytes())).unwrap();
        assert_eq!((s.columns[1].as_str(), cells(&s)), ("preço", vec![vec!["A", "1,5"]]));
        // Um título só, com vírgulas nas linhas; e um separador dentro do título.
        let s = read(&t.file("f.csv", b"Mensagem\nOi, tudo bem?\n\"a \"\"b\"\"\"\n")).unwrap();
        assert_eq!((s.columns.len(), cells(&s)), (1, vec![vec!["Oi, tudo bem?"], vec!["a \"b\""]]));
        assert_eq!(read(&t.file("g.csv", b"\"Nome, completo\";Idade\nAna;3\n")).unwrap().columns, ["Nome, completo", "Idade"]);
        assert!(read(&t.file("h.csv", b"a,b\n1,2\n3,4,5\n")).unwrap_err().to_string().contains("linha 3 tem mais colunas"));
        assert!(read(&t.file("c.csv", b"Nome;nome\n1;2\n")).unwrap_err().to_string().contains("duas vezes"));
        assert!(read(&t.file("d.csv", b"so;titulo\n")).is_err() && read(&t.file("e.csv", b"")).is_err());
        assert!(read(&t.0.join("nao-existe.xlsx")).unwrap_err().to_string().contains("não foi encontrada"));
    }

    #[test]
    fn csv_na_pagina_de_codigo_da_lingua() {
        let cases: [(&[u8], Lang, &str); 4] = [(b"\xcf\xf0\xe8\xe2\xe5\xf2", Lang::Ru, "Привет"), (b"\xc4\xe3\xba\xc3", Lang::Zh, "你好"), (b"Pre\xe7o", Lang::Pt, "Preço"), (b"Stra\xdfe", Lang::De, "Straße")];
        for (bytes, lang, want) in cases {
            assert_eq!(decode(bytes, lang), want);
            assert_eq!(decode(want.as_bytes(), lang), want, "o que já é UTF-8 não muda");
        }
    }

    #[test]
    fn txt_um_valor_por_linha() {
        let t = Temp::new();
        let s = read(&t.file("l.txt", "um; ainda um\n\n  dois\n".as_bytes())).unwrap();
        assert_eq!((s.columns[0].as_str(), cells(&s)), ("texto", vec![vec!["um; ainda um"], vec!["dois"]]));
        assert_eq!(s.rows[1].number, 3);
    }

    #[test]
    fn excel_ida_e_volta() {
        let t = Temp::new();
        let out = Output::new(t.0.clone());
        let row = |c: &[(&str, &str)]| c.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        out.add("Preços: hoje", row(&[("Produto", "=1+1"), ("Preço", "10.5"), ("Código", "00123")])).unwrap();
        out.add("Preços: hoje", row(&[("Preço", "7"), ("Telefone", "11987654321"), ("Cartão", "1234567890123456")])).unwrap();
        assert!(t.0.join("Preços_ hoje.parcial.jsonl").exists());
        out.add("PREÇOS_ hoje", row(&[("Preço", "1.299"), ("Código", "10.50")])).unwrap();
        assert!(out.finish().is_empty());
        assert!(!t.0.join("Preços_ hoje.parcial.jsonl").exists() && !t.0.join("Preços_ hoje.completo.jsonl").exists());

        let f = t.0.join("Preços_ hoje.xlsx");
        let s = read(&f).unwrap();
        assert_eq!(s.columns, ["Produto", "Preço", "Código", "Telefone", "Cartão"]);
        assert_eq!(cells(&s), [vec!["=1+1", "10.5", "00123", "", ""], vec!["", "7", "", "11987654321", "1234567890123456"], vec!["", "1.299", "10.50", "", ""]]);
        let mut book = calamine::open_workbook_auto(&f).unwrap();
        let range = book.worksheet_range_at(0).unwrap().unwrap();
        assert!(matches!(range.get_value((1, 1)), Some(Data::Float(f)) if *f == 10.5), "preço deveria ser número");
        assert!(matches!(range.get_value((1, 0)), Some(Data::String(_))), "fórmula deveria ser texto");
        assert!(matches!(range.get_value((3, 1)), Some(Data::String(_))), "1.299 pode ser mil e tanto");
    }

    #[test]
    fn o_ponto_e_decimal_em_ingles() {
        for (text, usual, english) in [("1.299", None, Some(1.299)), ("-1.299", None, Some(-1.299)), ("0.125", Some(0.125), Some(0.125)), ("10.5", Some(10.5), Some(10.5)), ("1,299", None, None), ("10.50", None, None), ("00123", None, None)] {
            assert_eq!((plain_number(text, false), plain_number(text, true)), (usual, english), "{text}");
        }
    }

    #[test]
    fn texto_grande_demais_fica_inteiro_ao_lado() {
        let t = Temp::new();
        let out = Output::new(t.0.clone());
        let long = "é".repeat(40_000);
        for text in [&*long, "curto"] {
            out.add("artigos", vec![("Texto".into(), text.into())]).unwrap();
        }
        let problems = out.finish();
        assert!(problems.len() == 1 && problems[0].contains("artigos.completo.jsonl") && problems[0].contains("cortados na planilha: 1."), "{problems:?}");
        let s = read(&t.0.join("artigos.xlsx")).unwrap();
        assert_eq!((s.rows[0].cells[0].chars().count(), s.rows[1].cells[0].as_str()), (MAX_CELL, "curto"));
        assert!(fs::read_to_string(t.0.join("artigos.completo.jsonl")).unwrap().contains(&long) && !t.0.join("artigos.parcial.jsonl").exists());
    }

    #[test]
    fn datas_do_excel() {
        let t = Temp::new();
        let f = t.0.join("d.xlsx");
        let mut book = rust_xlsxwriter::Workbook::new();
        let sheet = book.add_worksheet();
        let day = rust_xlsxwriter::Format::new().set_num_format("dd/mm/yyyy");
        sheet.write_string(2, 1, "Quando").unwrap();
        sheet.write_datetime_with_format(3, 1, rust_xlsxwriter::ExcelDateTime::from_ymd(2026, 12, 25).unwrap(), &day).unwrap();
        let hour = rust_xlsxwriter::Format::new().set_num_format("hh:mm");
        sheet.write_string(2, 2, "Hora").unwrap();
        sheet.write_datetime_with_format(3, 2, rust_xlsxwriter::ExcelDateTime::from_hms(14, 30, 0).unwrap(), &hour).unwrap();
        sheet.write_string(2, 3, "Soma").unwrap();
        sheet.write_number(3, 3, 0.1 + 0.2).unwrap();
        book.save(&f).unwrap();
        let s = read(&f).unwrap();
        assert_eq!((cells(&s), s.rows[0].number), (vec![vec!["25/12/2026", "14:30", "0.3"]], 4));
        for (iso, want) in [("2026-12-25T14:30:00", "25/12/2026 14:30"), ("2026-12-25", "25/12/2026"), ("que dia?", "que dia?")] {
            assert_eq!(cell_text(&Data::DateTimeIso(iso.into())), want);
        }
        let noon = chrono::NaiveDate::from_ymd_opt(2026, 3, 4).unwrap().and_hms_opt(12, 0, 0).unwrap();
        assert_eq!([moment(noon, "%m/%d/%Y"), moment(noon.date().into(), "%d.%m.%Y")], ["03/04/2026 12:00", "04.03.2026"]);
        for (iso, want) in [("PT14H30M00S", "14:30"), ("PT30H05M09S", "30:05:09"), ("P1D", "P1D")] {
            assert_eq!(cell_text(&Data::DurationIso(iso.into())), want);
        }
    }
}
