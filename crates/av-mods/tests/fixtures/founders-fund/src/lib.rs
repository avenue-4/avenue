use avenue_mod_api::EconomyCommand;
use avenue_mod_api::{AttachmentType, Codec, Command, Holder, Hook, Hooks, Money, MonthEvent, Registrar, SimHost};

/// Last month's residential population, saved with the city.
static LAST_POP: AttachmentType<u32> = AttachmentType::new("founders-fund", "last_pop", Codec::U32);

#[derive(Default)]
struct FoundersFund;

impl Hooks for FoundersFund {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.attachment(&LAST_POP);
    }

    /// Each month, pay 50 simoleons for every 1000 residents gained since last month.
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let pop = host.residential_population();
        let last = LAST_POP.get(host, Holder::City).unwrap_or(pop);
        if pop > last {
            host.command(Command::Economy(EconomyCommand::Deposit(Money((pop - last) as i64 / 1000 * 50))));
            host.log(&format!("grant for {} new residents", pop - last));
        }
        LAST_POP.set(host, Holder::City, pop);
    }
}

avenue_mod_api::export!(FoundersFund);
