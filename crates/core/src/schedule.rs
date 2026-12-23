//! Quando um agendamento roda.

use crate::{model::{Schedule, When}, ensure, t};
use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Days, Duration, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeZone};

fn time(text: &str) -> Result<NaiveTime> {
    NaiveTime::parse_from_str(text, "%H:%M").or_else(|_| NaiveTime::parse_from_str(text, "%H:%M:%S")).context(t!("horário inválido"))
}

/// Num dia em que o relógio pula essa hora (horário de verão), vale a hora seguinte.
fn local<Tz: TimeZone>(tz: &Tz, at: NaiveDateTime) -> Option<DateTime<Tz>> {
    tz.from_local_datetime(&at).earliest().or_else(|| tz.from_local_datetime(&(at + Duration::hours(1))).earliest())
}

fn last_day(year: i32, month: u32) -> u32 {
    let next = if month == 12 { NaiveDate::from_ymd_opt(year + 1, 1, 1) } else { NaiveDate::from_ymd_opt(year, month + 1, 1) };
    next.and_then(|d| d.pred_opt()).map_or(28, |d| d.day())
}

/// Próxima vez depois de `after`. `None` quando não há mais nenhuma.
pub fn next<Tz: TimeZone>(when: &When, after: &DateTime<Tz>) -> Result<Option<DateTime<Tz>>> {
    let (tz, today) = (after.timezone(), after.naive_local().date());
    let later = |at: NaiveDateTime| local(&tz, at).filter(|t| t > after);
    Ok(match when {
        When::Once { at } => {
            let at = NaiveDateTime::parse_from_str(at, "%Y-%m-%dT%H:%M").or_else(|_| NaiveDateTime::parse_from_str(at, "%Y-%m-%dT%H:%M:%S")).context(t!("data inválida"))?;
            later(at)
        }
        When::Daily { time: t, days } => {
            ensure!(days.iter().all(|d| *d < 7), "dia da semana inválido");
            let t = time(t)?;
            (0..=7)
                .filter_map(|n| today.checked_add_days(Days::new(n)))
                .filter(|d| days.is_empty() || days.contains(&d.weekday().num_days_from_sunday()))
                .find_map(|d| later(d.and_time(t)))
        }
        When::Monthly { day, time: t } => {
            ensure!((1..=31).contains(day), "dia do mês inválido");
            let t = time(t)?;
            (0..=2).find_map(|n| {
                let month0 = today.month0() + n;
                let (y, m) = (today.year() + (month0 / 12) as i32, month0 % 12 + 1);
                later(NaiveDate::from_ymd_opt(y, m, (*day).min(last_day(y, m)))?.and_time(t))
            })
        }
        When::Every { minutes } => {
            ensure!((1..=43_200).contains(minutes), "o intervalo vai de 1 minuto a 30 dias");
            Some(after.clone() + Duration::minutes(i64::from(*minutes)))
        }
    })
}

fn zone_minutes<Tz: TimeZone>(t: &DateTime<Tz>) -> i32 {
    t.offset().fix().local_minus_utc() / 60
}

/// Marca a próxima vez e o fuso em que ela foi calculada. Um intervalo não depende do relógio.
pub fn mark<Tz: TimeZone>(s: &mut Schedule, next: Option<DateTime<Tz>>) {
    s.zone_minutes = next.as_ref().filter(|_| !matches!(s.when, When::Every { .. })).map(zone_minutes);
    s.next_run_at = next.map(|t| t.to_utc().to_rfc3339());
}

/// "Às 9h" continua às 9h quando o computador troca de fuso. Devolve se a próxima vez mudou.
pub fn follow_zone<Tz: TimeZone>(s: &mut Schedule, tz: &Tz) -> bool {
    let at = s.next_run_at.as_deref().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.to_utc());
    let (Some(at), Some(before)) = (at, s.zone_minutes) else { return false };
    if zone_minutes(&at.with_timezone(tz)) == before {
        return false;
    }
    let Some(same_clock) = local(tz, at.naive_utc() + Duration::minutes(before.into())) else { return false };
    mark(s, Some(same_clock));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn at(text: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(&format!("{text}:00-03:00")).unwrap()
    }
    fn check(when: When, after: &str, want: Option<&str>) {
        assert_eq!(next(&when, &at(after)).unwrap(), want.map(at), "{when:?} depois de {after}");
    }

    #[test]
    fn uma_vez_e_intervalo() {
        let once = When::Once { at: "2026-12-25T09:00".into() };
        check(once.clone(), "2026-12-21T10:00", Some("2026-12-25T09:00"));
        check(once, "2026-12-25T09:00", None);
        check(When::Every { minutes: 90 }, "2026-12-21T23:00", Some("2026-12-22T00:30"));
        assert!(next(&When::Every { minutes: 0 }, &at("2026-12-21T23:00")).is_err());
        assert!(next(&When::Once { at: "amanhã".into() }, &at("2026-12-21T23:00")).is_err());
    }

    #[test]
    fn diario_e_dias_da_semana() {
        let daily = |days: &[u32]| When::Daily { time: "09:00".into(), days: days.to_vec() };
        check(daily(&[]), "2026-12-21T08:59", Some("2026-12-21T09:00"));
        check(daily(&[]), "2026-12-21T09:00", Some("2026-12-22T09:00"));
        // 21/12/2026 é segunda-feira.
        check(daily(&[1]), "2026-12-21T09:00", Some("2026-12-28T09:00"));
        check(daily(&[0, 5]), "2026-12-21T09:00", Some("2026-12-25T09:00"));
        assert!(next(&When::Daily { time: "25:00".into(), days: vec![] }, &at("2026-12-21T09:00")).is_err());
    }

    #[test]
    fn mensal_em_meses_curtos_e_virada_de_ano() {
        let monthly = |day| When::Monthly { day, time: "09:00".into() };
        check(monthly(31), "2027-02-01T00:00", Some("2027-02-28T09:00"));
        check(monthly(31), "2028-02-28T10:00", Some("2028-02-29T09:00"));
        check(monthly(5), "2026-12-21T09:00", Some("2027-01-05T09:00"));
    }

    #[test]
    fn trocar_o_fuso_mantem_a_hora_do_relogio() {
        let nine = at("2026-12-25T09:00");
        let zone = |hours: i32| FixedOffset::east_opt(hours * 3600).unwrap();
        let daily = When::Daily { time: "09:00".into(), days: vec![] };
        for (when, hours, want) in [
            (daily.clone(), -3, "12:00"), (daily.clone(), 0, "09:00"), (daily, -5, "14:00"),
            (When::Once { at: "2026-12-25T09:00".into() }, 0, "09:00"), (When::Every { minutes: 60 }, 0, "12:00"),
        ] {
            let mut s = Schedule { when, ..Default::default() };
            mark(&mut s, Some(nine));
            assert_eq!(s.next_run_at.as_deref(), Some("2026-12-25T12:00:00+00:00"));
            assert_eq!(follow_zone(&mut s, &zone(hours)), want != "12:00", "{:?} em {hours}", s.when);
            assert_eq!(s.next_run_at, Some(format!("2026-12-25T{want}:00+00:00")), "{:?} em {hours}", s.when);
            assert!(!follow_zone(&mut s, &zone(hours)), "mudou outra vez no mesmo fuso");
        }
        // Os agendamentos de antes não dizem o fuso.
        let mut old = Schedule { next_run_at: Some("2026-12-25T12:00:00+00:00".into()), ..Default::default() };
        assert!(!follow_zone(&mut old, &zone(0)));
    }

    /// Fuso inventado em que o relógio pula da 0h para a 1h em 01/11/2026.
    #[test]
    fn hora_que_nao_existe_no_horario_de_verao() {
        #[derive(Clone, Debug)]
        struct Verao;
        impl TimeZone for Verao {
            type Offset = FixedOffset;
            fn from_offset(_: &FixedOffset) -> Self { Verao }
            fn offset_from_local_date(&self, _: &NaiveDate) -> chrono::MappedLocalTime<FixedOffset> { unimplemented!() }
            fn offset_from_local_datetime(&self, l: &NaiveDateTime) -> chrono::MappedLocalTime<FixedOffset> {
                let jump = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap().and_hms_opt(0, 0, 0).unwrap();
                if *l < jump { chrono::MappedLocalTime::Single(FixedOffset::west_opt(3 * 3600).unwrap()) }
                else if *l < jump + Duration::hours(1) { chrono::MappedLocalTime::None }
                else { chrono::MappedLocalTime::Single(FixedOffset::west_opt(2 * 3600).unwrap()) }
            }
            fn offset_from_utc_date(&self, _: &NaiveDate) -> FixedOffset { unimplemented!() }
            fn offset_from_utc_datetime(&self, u: &NaiveDateTime) -> FixedOffset {
                let jump = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap().and_hms_opt(3, 0, 0).unwrap();
                FixedOffset::west_opt(if *u < jump { 3 } else { 2 } * 3600).unwrap()
            }
        }
        let after = Verao.from_local_datetime(&NaiveDate::from_ymd_opt(2026, 10, 31).unwrap().and_hms_opt(12, 0, 0).unwrap()).unwrap();
        let t = next(&When::Daily { time: "00:30".into(), days: vec![] }, &after).unwrap().unwrap();
        assert_eq!(t.naive_local().to_string(), "2026-11-01 01:30:00");
    }
}
