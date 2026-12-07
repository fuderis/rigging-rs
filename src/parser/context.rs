use super::ParseError;
use crate::prelude::*;

use std::str::FromStr;

/// Execution context passed to command handlers.
///
/// Holds all key-value mappings for extracted positional arguments and parsed flags.
#[derive(Debug, Default)]
pub struct Context {
    /// Internal lookup map storing raw argument keys and their extracted string values.
    pub args: HashMap<String, String>,
    /// Values captured by catch-all `{name..}` patterns, kept as separate arguments.
    pub lists: HashMap<String, Vec<String>>,
}

impl Context {
    /// Signals to router that the current handler refuses to process the request.
    /// Parser will intercept this error and continue the standard fallback (search for similar commands / help).
    pub fn skip<T>(&self) -> Result<T, Error> {
        Err(ParseError::Skip.into())
    }

    /// Retrieves a required argument and parses it into the target type `T`.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The argument with the specified `key` does not exist in the context.
    /// - The argument value is empty.
    /// - Parsing the raw string value into type `T` via [`FromStr`] fails.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let port: u16 = ctx.get("port")?;
    /// ```
    pub fn get<T: FromStr>(&self, key: &str) -> Result<T, Error>
    where
        T::Err: std::error::Error + Send + Sync + 'static,
    {
        let raw = self
            .args
            .get(key)
            .ok_or_else(|| ParseError::UnexpectedArgument(key.to_owned()))?;

        if raw.is_empty() {
            return Err(ParseError::EmptyArgument(key.to_owned()).into());
        }

        raw.parse::<T>().map_err(|e| {
            ParseError::InvalidArgument {
                key: key.to_owned(),
                source: Box::new(e),
            }
            .into()
        })
    }

    /// Retrieves an optional argument and parses it into `Option<T>`.
    ///
    /// If the argument is missing or contains an empty string, this method returns `Ok(None)`
    /// without attempting to parse.
    ///
    /// # Errors
    ///
    /// Returns an error if the argument is present and non-empty, but parsing into type `T`
    /// via [`FromStr`] fails.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let uid: Option<u32> = ctx.get_opt("uid")?;
    /// ```
    pub fn get_opt<T: FromStr>(&self, key: &str) -> Result<Option<T>, Error>
    where
        T::Err: std::error::Error + Send + Sync + 'static,
    {
        match self.args.get(key) {
            None => Ok(None),
            Some(raw) if raw.is_empty() => Ok(None),
            Some(raw) => raw.parse::<T>().map(Some).map_err(|e| {
                ParseError::InvalidArgument {
                    key: key.to_owned(),
                    source: Box::new(e),
                }
                .into()
            }),
        }
    }

    /// Retrieves a raw string slice reference for an argument, if present.
    ///
    /// Unlike [`get`](Self::get), this method does not validate whether the string is empty
    /// and performs no type conversions.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// if let Some(path) = ctx.get_str("config") {
    ///     println!("Using config path: {}", path);
    /// }
    /// ```
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.args.get(key).map(|s| s.as_str())
    }

    /// Evaluates whether an argument represents a truthy boolean value.
    ///
    /// Returns `true` if the argument is present and equals `"true"` or `"1"`.
    /// Returns `false` for any other value, empty string, or missing key.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let verbose = ctx.get_bool("verbose");
    /// ```
    pub fn get_bool(&self, key: &str) -> bool {
        self.args
            .get(key)
            .map(|v| v == "true" || v == "1")
            .unwrap_or(false)
    }

    /// Returns the arguments captured by a catch-all `{name..}` pattern,
    /// exactly as they were passed (no splitting, no joining).
    ///
    /// For an unnamed `{..}` the key is `"rest"`.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// // cmd run {payload..}  ->  cmd run "hello world" foo
    /// let payload = ctx.get_list("payload").unwrap_or(&[]);
    /// assert_eq!(payload, ["hello world", "foo"]);
    /// ```
    pub fn get_list(&self, key: &str) -> Option<&[String]> {
        self.lists.get(key).map(|v| v.as_slice())
    }

    /// Same as [`get_list`](Self::get_list), but parses every element into `T`.
    pub fn get_list_as<T: FromStr>(&self, key: &str) -> Result<Vec<T>, Error>
    where
        T::Err: std::error::Error + Send + Sync + 'static,
    {
        let items = self
            .lists
            .get(key)
            .ok_or_else(|| ParseError::UnexpectedArgument(key.to_owned()))?;

        items
            .iter()
            .map(|raw| {
                raw.parse::<T>().map_err(|e| {
                    Error::from(ParseError::InvalidArgument {
                        key: key.to_owned(),
                        source: Box::new(e),
                    })
                })
            })
            .collect()
    }
}
