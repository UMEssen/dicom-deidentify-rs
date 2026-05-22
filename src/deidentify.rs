use crate::action::{ActionCode, EffectiveAction};
use crate::error::{DeidentifyError, Result};
use crate::profile::{ProfileOption, PROFILE};
use crate::uid::UidMapper;
use crate::vr::{self, VrClass};

use chrono::{NaiveDate, NaiveTime};
use dicom_core::value::{DataSetSequence, Value};
use dicom_core::{DataElement, PrimitiveValue, Tag, VR};
use dicom_dictionary_std::tags;
use dicom_object::{FileDicomObject, InMemDicomObject};
use std::collections::HashMap;
use std::sync::Arc;

/// A date shifter, pre-bound to a reference date. Maps an original date to its shifted value.
pub type DateShifter = dyn Fn(NaiveDate) -> NaiveDate;
/// A time shifter, pre-bound to a reference time.
pub type TimeShifter = dyn Fn(NaiveTime) -> NaiveTime;

/// Side-effecting handler invoked for every tag before the standard logic. Returning
/// `true` means the handler took responsibility for the tag and the default Supplement
/// 142 behavior is skipped (mirrors the Scala `CleaningFunction` special handlers).
pub type SpecialHandler =
    Box<dyn FnMut(&mut InMemDicomObject, Tag, &DateShifter, &TimeShifter) -> bool + Send>;

/// Override for the default cleaning of a resolved [`EffectiveAction`]. Returning `true`
/// suppresses the built-in behavior for that action.
pub type CleaningFn =
    Box<dyn FnMut(&mut InMemDicomObject, Tag, VR, &DateShifter, &TimeShifter) -> bool + Send>;

type RefDateFn = Box<dyn Fn(&InMemDicomObject) -> NaiveDate + Send + Sync>;
type RefTimeFn = Box<dyn Fn(&InMemDicomObject) -> NaiveTime + Send + Sync>;
type DateShiftFn = Arc<dyn Fn(NaiveDate, NaiveDate) -> NaiveDate + Send + Sync>;
type TimeShiftFn = Arc<dyn Fn(NaiveTime, NaiveTime) -> NaiveTime + Send + Sync>;

fn epoch() -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).unwrap()
}
fn noon() -> NaiveTime {
    NaiveTime::from_hms_opt(12, 0, 0).unwrap()
}

/// Configurable DICOM de-identifier. Build one fluently, then call [`Deidentify::deidentify`]
/// (dataset only) or [`Deidentify::deidentify_file`] (dataset + file-meta reconciliation).
///
/// De-identification is applied in place. A single instance keeps a [`UidMapper`] so that
/// repeated de-identification of instances from the same study/series keeps UID references
/// consistent — reuse the same `Deidentify` (or supply a shared mapper) across those files.
pub struct Deidentify {
    keep: Vec<Tag>,
    options: Vec<ProfileOption>,
    handlers: Vec<SpecialHandler>,
    dummy_default: String,
    dummy_lookup: HashMap<Tag, String>,
    cleaning_overrides: HashMap<EffectiveAction, CleaningFn>,
    uid_mapper: UidMapper,
    reference_date: RefDateFn,
    reference_time: RefTimeFn,
    date_shift: DateShiftFn,
    time_shift: TimeShiftFn,
}

impl Default for Deidentify {
    fn default() -> Self {
        Self::new()
    }
}

impl Deidentify {
    pub fn new() -> Self {
        Deidentify {
            keep: Vec::new(),
            options: vec![ProfileOption::Basic],
            handlers: Vec::new(),
            dummy_default: "dummy".to_string(),
            dummy_lookup: HashMap::new(),
            cleaning_overrides: HashMap::new(),
            uid_mapper: UidMapper::new(),
            // Default reference date: PatientBirthDate (else epoch -> no net date shift).
            reference_date: Box::new(|obj| {
                read_str(obj, tags::PATIENT_BIRTH_DATE)
                    .and_then(|s| parse_da(&s))
                    .unwrap_or_else(epoch)
            }),
            // Default reference time: StudyTime (else midnight, as in the Scala default).
            reference_time: Box::new(|obj| {
                read_str(obj, tags::STUDY_TIME)
                    .and_then(|s| parse_tm(&s))
                    .unwrap_or_else(|| NaiveTime::from_hms_opt(0, 0, 0).unwrap())
            }),
            // Re-base every date so the reference date maps to the epoch (intervals preserved).
            date_shift: Arc::new(|reference, d| {
                epoch()
                    .checked_add_signed(d.signed_duration_since(reference))
                    .unwrap_or_else(epoch)
            }),
            // Re-base every time so the reference time maps to noon.
            time_shift: Arc::new(|reference, t| {
                noon()
                    .overflowing_add_signed(t.signed_duration_since(reference))
                    .0
            }),
        }
    }

    // ----- builder -----------------------------------------------------------------

    /// Tags to leave completely untouched (skipped before any other logic).
    pub fn keep(mut self, tags: impl IntoIterator<Item = Tag>) -> Self {
        self.keep.extend(tags);
        self
    }

    /// Set the profile options. [`ProfileOption::Basic`] is always the baseline; the
    /// options listed here override it where they speak (later entries win), exactly as
    /// the Scala `foldLeft` did. Replaces any previously set options.
    pub fn with_options(mut self, options: impl IntoIterator<Item = ProfileOption>) -> Self {
        self.options = options.into_iter().collect();
        self
    }

    /// Add a special handler. Handlers run for every tag, in registration order; the first
    /// to return `true` short-circuits the default behavior for that tag.
    pub fn add_special_handler(mut self, handler: SpecialHandler) -> Self {
        self.handlers.push(handler);
        self
    }

    /// Configure dummy replacement values: a default plus per-tag overrides.
    pub fn with_dummies(
        mut self,
        default: impl Into<String>,
        lookup: HashMap<Tag, String>,
    ) -> Self {
        self.dummy_default = default.into();
        self.dummy_lookup = lookup;
        self
    }

    /// Override the cleaning behavior for a resolved action.
    pub fn with_cleaning_fn(mut self, action: EffectiveAction, f: CleaningFn) -> Self {
        self.cleaning_overrides.insert(action, f);
        self
    }

    /// Supply a (possibly shared / pre-seeded) UID mapper for the `U` action.
    pub fn with_uid_mapper(mut self, mapper: UidMapper) -> Self {
        self.uid_mapper = mapper;
        self
    }

    /// Override how the reference date is derived from the dataset (bound before mutation).
    pub fn with_reference_date(
        mut self,
        f: impl Fn(&InMemDicomObject) -> NaiveDate + Send + Sync + 'static,
    ) -> Self {
        self.reference_date = Box::new(f);
        self
    }

    /// Override how the reference time is derived from the dataset (bound before mutation).
    pub fn with_reference_time(
        mut self,
        f: impl Fn(&InMemDicomObject) -> NaiveTime + Send + Sync + 'static,
    ) -> Self {
        self.reference_time = Box::new(f);
        self
    }

    /// Override the date-shift function `(reference_date, value) -> shifted`.
    pub fn with_date_shift(
        mut self,
        f: impl Fn(NaiveDate, NaiveDate) -> NaiveDate + Send + Sync + 'static,
    ) -> Self {
        self.date_shift = Arc::new(f);
        self
    }

    /// Override the time-shift function `(reference_time, value) -> shifted`.
    pub fn with_time_shift(
        mut self,
        f: impl Fn(NaiveTime, NaiveTime) -> NaiveTime + Send + Sync + 'static,
    ) -> Self {
        self.time_shift = Arc::new(f);
        self
    }

    // ----- execution ---------------------------------------------------------------

    /// De-identify a dataset in place.
    pub fn deidentify(&mut self, obj: &mut InMemDicomObject) -> Result<()> {
        // Bind reference date/time BEFORE any mutation, then thread the partially-applied
        // shifters through the whole (recursive) walk.
        let ref_date = (self.reference_date)(obj);
        let ref_time = (self.reference_time)(obj);
        let date_fn = self.date_shift.clone();
        let time_fn = self.time_shift.clone();
        let dsf: Box<DateShifter> = Box::new(move |d| date_fn(ref_date, d));
        let tsf: Box<TimeShifter> = Box::new(move |t| time_fn(ref_time, t));
        self.walk(obj, dsf.as_ref(), tsf.as_ref())
    }

    /// De-identify a whole file object: the dataset, then reconcile the file-meta group so
    /// `MediaStorage*UID` stay consistent with the (possibly remapped) dataset UIDs.
    pub fn deidentify_file(&mut self, file: &mut FileDicomObject<InMemDicomObject>) -> Result<()> {
        self.deidentify(file)?; // deref coercion: &mut FileDicomObject -> &mut InMemDicomObject

        if let Some(sop_instance) = read_str(file, tags::SOP_INSTANCE_UID) {
            file.meta_mut().media_storage_sop_instance_uid = sop_instance;
        }
        if let Some(sop_class) = read_str(file, tags::SOP_CLASS_UID) {
            file.meta_mut().media_storage_sop_class_uid = sop_class;
        }
        // Reconciling the UIDs can change their length, so the cached file-meta group
        // length must be recomputed — otherwise the written meta section length is wrong
        // and the data set is read back at the wrong offset.
        file.meta_mut().update_information_group_length();
        Ok(())
    }

    /// The recursive core. Tags are collected first so the dataset can be mutated freely
    /// during the loop.
    fn walk(
        &mut self,
        obj: &mut InMemDicomObject,
        dsf: &DateShifter,
        tsf: &TimeShifter,
    ) -> Result<()> {
        let tags: Vec<Tag> = obj.tags().collect();
        for tag in tags {
            // 1. user-kept tags are untouched
            if self.keep.contains(&tag) {
                continue;
            }
            // 2. special handlers (may mutate/remove and claim the tag)
            if self.run_handlers(obj, tag, dsf, tsf) {
                continue;
            }
            // tag may have been removed by a handler
            let vr = match obj.get(tag) {
                Some(e) => e.vr(),
                None => continue,
            };
            // 3. resolve the action code for THIS tag (now done for sequences too)
            let action = self.resolve_action(tag);

            if vr == VR::SQ {
                // 4. corrected sequence handling
                self.handle_sequence(obj, tag, action, dsf, tsf)?;
            } else if let Some(act) = action {
                // 5. non-sequence: apply the resolved action
                self.apply_action(obj, tag, vr, act, dsf, tsf)?;
            }
            // non-sequence with no matching profile rule -> left unchanged (per Supp. 142)
        }
        Ok(())
    }

    /// Fold the configured profile options over the matching table entry. Returns `None`
    /// when no rule matches the tag.
    fn resolve_action(&self, tag: Tag) -> Option<EffectiveAction> {
        let entry = PROFILE.iter().find(|e| e.matcher.matches(tag))?;
        let mut code: Option<ActionCode> = None;
        for opt in &self.options {
            if let Some(c) = opt.resolve(&entry.attribute) {
                code = Some(c);
            }
        }
        Some(code.unwrap_or(entry.attribute.basic_profile).effective())
    }

    fn run_handlers(
        &mut self,
        obj: &mut InMemDicomObject,
        tag: Tag,
        dsf: &DateShifter,
        tsf: &TimeShifter,
    ) -> bool {
        for h in self.handlers.iter_mut() {
            if h(obj, tag, dsf, tsf) {
                return true;
            }
        }
        false
    }

    /// Apply the correct action to a *sequence* attribute.
    ///
    /// This is the fix for the original library's bug: rather than unconditionally
    /// recursing into every sequence, we honor the resolved action.
    /// - `K` / no matching rule / `C` / `U` -> recurse and clean the contents
    ///   (Supp. 142: "K = keep, cleaned for sequences"; unmatched sequences are still
    ///   descended into so nested listed PHI is scrubbed).
    /// - `X` family -> remove the whole sequence.
    /// - `Z` / `D` family -> replace with a zero-length (empty) sequence.
    fn handle_sequence(
        &mut self,
        obj: &mut InMemDicomObject,
        tag: Tag,
        action: Option<EffectiveAction>,
        dsf: &DateShifter,
        tsf: &TimeShifter,
    ) -> Result<()> {
        match action {
            None
            | Some(EffectiveAction::Keep)
            | Some(EffectiveAction::Clean)
            | Some(EffectiveAction::Uid) => self.recurse_sequence(obj, tag, dsf, tsf)?,
            Some(EffectiveAction::Remove) => {
                obj.remove_element(tag);
            }
            Some(EffectiveAction::Dummy) => empty_sequence(obj, tag),
        }
        Ok(())
    }

    fn recurse_sequence(
        &mut self,
        obj: &mut InMemDicomObject,
        tag: Tag,
        dsf: &DateShifter,
        tsf: &TimeShifter,
    ) -> Result<()> {
        let mut err: Option<DeidentifyError> = None;
        obj.update_value(tag, |v| {
            if let Some(items) = v.items_mut() {
                for item in items.iter_mut() {
                    if let Err(e) = self.walk(item, dsf, tsf) {
                        err = Some(e);
                        break;
                    }
                }
            }
        });
        match err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn apply_action(
        &mut self,
        obj: &mut InMemDicomObject,
        tag: Tag,
        vr: VR,
        action: EffectiveAction,
        dsf: &DateShifter,
        tsf: &TimeShifter,
    ) -> Result<()> {
        // user override for this action wins if it claims the tag
        if let Some(f) = self.cleaning_overrides.get_mut(&action) {
            if f(obj, tag, vr, dsf, tsf) {
                return Ok(());
            }
        }

        match action {
            EffectiveAction::Remove => {
                obj.remove_element(tag);
            }
            EffectiveAction::Keep => { /* keep unchanged */ }
            EffectiveAction::Uid => self.apply_uid(obj, tag),
            EffectiveAction::Dummy => self.apply_dummy(obj, tag, vr),
            EffectiveAction::Clean => {
                if vr::is_temporal(vr) {
                    shift_temporal(obj, tag, vr, dsf, tsf);
                } else {
                    self.apply_dummy(obj, tag, vr);
                }
            }
        }
        Ok(())
    }

    fn apply_uid(&mut self, obj: &mut InMemDicomObject, tag: Tag) {
        let current = read_str(obj, tag);
        if let Some(src) = current {
            let mapped = self.uid_mapper.map(&src);
            obj.put_str(tag, VR::UI, mapped);
        }
    }

    /// Replace a value with a dummy/zero-length value consistent with its VR.
    fn apply_dummy(&self, obj: &mut InMemDicomObject, tag: Tag, vr: VR) {
        match vr::classify(vr) {
            VrClass::Temporal => {
                let dummy = match vr {
                    VR::DA => "19700101",
                    VR::TM => "000000",
                    _ => "19700101000000", // DT
                };
                obj.put_str(tag, vr, dummy);
            }
            VrClass::PersonName | VrClass::Text => {
                let dummy = self.dummy_for(tag);
                obj.put_str(tag, vr, dummy);
            }
            VrClass::Integer => {
                obj.put(DataElement::new(tag, vr, PrimitiveValue::from(0_i32)));
            }
            VrClass::Float => {
                obj.put(DataElement::new(tag, vr, PrimitiveValue::from(0.0_f32)));
            }
            VrClass::Binary => {
                let dummy = self.dummy_for(tag).into_bytes();
                obj.put(DataElement::new(tag, vr, PrimitiveValue::from(dummy)));
            }
            // Sequences are handled by handle_sequence and never reach here.
            VrClass::Sequence => {}
        }
    }

    fn dummy_for(&self, tag: Tag) -> String {
        self.dummy_lookup
            .get(&tag)
            .cloned()
            .unwrap_or_else(|| self.dummy_default.clone())
    }
}

// ----- free helpers ----------------------------------------------------------------

fn empty_sequence(obj: &mut InMemDicomObject, tag: Tag) {
    let empty: Vec<InMemDicomObject> = Vec::new();
    obj.put(DataElement::new(
        tag,
        VR::SQ,
        Value::from(DataSetSequence::from(empty)),
    ));
}

/// Read an element's value as a trimmed, null-stripped string.
fn read_str(obj: &InMemDicomObject, tag: Tag) -> Option<String> {
    obj.get(tag)
        .and_then(|e| e.value().to_str().ok())
        .map(|cow| cow.trim().trim_end_matches('\0').trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Apply the bound date/time shifter to a temporal attribute, in place.
fn shift_temporal(
    obj: &mut InMemDicomObject,
    tag: Tag,
    vr: VR,
    dsf: &DateShifter,
    tsf: &TimeShifter,
) {
    let Some(raw) = read_str(obj, tag) else {
        return;
    };
    match vr {
        VR::DA => {
            if let Some(d) = parse_da(&raw) {
                obj.put_str(tag, vr, format_da(dsf(d)));
            }
        }
        VR::TM => {
            if let Some(t) = parse_tm(&raw) {
                obj.put_str(tag, vr, format_tm(tsf(t)));
            }
        }
        VR::DT => {
            // Shift the date component, preserve the time-of-day / offset remainder.
            if let Some(d) = raw.get(..8).and_then(parse_da) {
                let shifted = format_da(dsf(d));
                obj.put_str(tag, vr, format!("{}{}", shifted, &raw[8..]));
            }
        }
        _ => {}
    }
}

fn parse_da(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%Y%m%d").ok()
}

fn format_da(d: NaiveDate) -> String {
    d.format("%Y%m%d").to_string()
}

/// Parse a DICOM TM value (`HH[MM[SS[.ffffff]]]`) leniently, padding missing components.
fn parse_tm(s: &str) -> Option<NaiveTime> {
    let mut digits: String = s
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.len() < 2 {
        return None;
    }
    while digits.len() < 6 {
        digits.push('0');
    }
    let h: u32 = digits[0..2].parse().ok()?;
    let m: u32 = digits[2..4].parse().ok()?;
    let sec: u32 = digits[4..6].parse().ok()?;
    NaiveTime::from_hms_opt(h, m, sec)
}

fn format_tm(t: NaiveTime) -> String {
    t.format("%H%M%S").to_string()
}
